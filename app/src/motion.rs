//! Short, event-driven visual transitions. No timer or allocation of their own.
use std::time::Instant;

/// One compositor-paced request at a time, on a sleeping worker, never on the UI thread.
/// Dropping the sender on close releases the worker; the generation rejects stale messages.
pub struct FrameClock(std::sync::mpsc::SyncSender<std::time::Duration>);

impl FrameClock {
    pub fn new(hwnd: usize, message: u32, generation: usize) -> Option<Self> {
        use windows::Win32::{Foundation::{HWND, LPARAM, WPARAM}, Graphics::Dwm::DwmFlush, UI::WindowsAndMessaging::PostMessageW};
        let (tx, rx) = std::sync::mpsc::sync_channel::<std::time::Duration>(1);
        let _worker = std::thread::Builder::new().name("spotibarx-frame".into()).stack_size(128*1024).spawn(move || {
            let mut last_post = None::<Instant>;
            while let Ok(period) = rx.recv() {
                let at = Instant::now();
                let ok = unsafe { DwmFlush() }.is_ok();
                // On hidden/non-composited desktops DwmFlush may return immediately.
                if !ok || at.elapsed() < std::time::Duration::from_millis(1) {
                    // Subtract the time already spent rendering the previous frame.
                    // A new sequence after an idle interval starts only one frame later.
                    let previous = last_post.filter(|p| at.duration_since(*p) < period).unwrap_or(at);
                    std::thread::sleep(period.saturating_sub(previous.elapsed()));
                }
                last_post = Some(Instant::now());
                unsafe {
                    if PostMessageW(Some(HWND(hwnd as *mut _)), message, WPARAM(generation), LPARAM(0)).is_err() { break; }
                }
            }
        }).ok()?;
        Some(Self(tx))
    }

    pub fn request(&self, period: std::time::Duration) -> bool {
        self.0.try_send(period).is_ok()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Tween {
    from: f32,
    to: f32,
    value: f32,
    start: Option<Instant>,
}

impl Tween {
    pub fn at(value: f32) -> Self {
        Self { from: value, to: value, value, start: None }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn moving(&self) -> bool {
        self.start.is_some()
    }

    /// Re-target from the last displayed value, including if the direction changes mid-flight.
    /// Returns true only while another frame is needed.
    pub fn step(&mut self, now: Instant, target: f32, enabled: bool) -> bool {
        self.step_for(now, target, enabled, 0.15)
    }

    fn step_for(&mut self, now: Instant, target: f32, enabled: bool, seconds: f32) -> bool {
        if !enabled {
            *self = Self::at(target);
            return false;
        }
        if self.to != target {
            self.from = self.value;
            self.to = target;
            self.start = (self.from != target).then_some(now);
        }
        if let Some(at) = self.start {
            let t = (now.saturating_duration_since(at).as_secs_f32() / seconds).min(1.0);
            self.value = self.from + (self.to - self.from) * (1.0 - (1.0 - t).powi(3));
            if t == 1.0 {
                *self = Self::at(target);
            }
        }
        self.moving()
    }
}

/// Hover/press states use a bounded set of outgoing fills, rather than storing one per list row.
#[derive(Clone, Copy, Debug)]
pub struct Fills<T: Copy + Eq> {
    slots: [(Option<T>, Tween); 8],
}

impl<T: Copy + Eq> Default for Fills<T> {
    fn default() -> Self {
        Self { slots: [(None, Tween::default()); 8] }
    }
}

impl<T: Copy + Eq> Fills<T> {
    pub fn value(&self, key: T) -> f32 {
        self.slots.iter().find(|(k, _)| *k == Some(key)).map_or(0.0, |(_, t)| t.value())
    }

    pub fn step(&mut self, now: Instant, hot: Option<T>, held: bool, enabled: bool) -> bool {
        self.step_with(now, hot, held, enabled, |_| 0.15)
    }

    pub fn step_with(&mut self, now: Instant, hot: Option<T>, held: bool, enabled: bool, duration: impl Fn(T) -> f32) -> bool {
        let mut moving = false;
        for (key, t) in &mut self.slots {
            let Some(k) = *key else { continue };
            let target = if *key == hot { if held { 2.0 } else { 1.0 } } else { 0.0 };
            moving |= t.step_for(now, target, enabled, duration(k));
            if !t.moving() && target == 0.0 {
                *key = None;
            }
        }
        if let Some(hot) = hot.filter(|h| !self.slots.iter().any(|(k, _)| *k == Some(*h))) {
            // Even very fast pointer movement cannot retain an unbounded number of old fills.
            let slot = self.slots.iter_mut().min_by(|(ka, a), (kb, b)| {
                ka.is_some().cmp(&kb.is_some()).then_with(|| a.value().total_cmp(&b.value()))
            }).expect("fixed nonempty slots");
            *slot = (Some(hot), Tween::default());
            moving |= slot.1.step_for(now, if held { 2.0 } else { 1.0 }, enabled, duration(hot));
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn reversal_starts_at_the_displayed_value_and_stops() {
        let start = Instant::now();
        let mut t = Tween::default();
        assert!(t.step(start, 1.0, true));
        assert!(t.step(start + Duration::from_millis(60), 1.0, true));
        let value = t.value();
        assert!(value > 0.5 && value < 1.0);
        assert!(t.step(start + Duration::from_millis(60), 0.0, true));
        assert_eq!(t.value(), value);
        assert!(!t.step(start + Duration::from_millis(210), 0.0, true));
        assert_eq!(t.value(), 0.0);
    }

    #[test]
    fn disabled_animations_snap_and_need_no_frame() {
        let now = Instant::now();
        let mut t = Tween::default();
        assert!(!t.step(now, 2.0, false));
        assert_eq!(t.value(), 2.0);
        let mut fills = Fills::default();
        assert!(!fills.step(now, Some(42), true, false));
        assert_eq!(fills.value(42), 2.0);
        assert!(!fills.step(now, None, false, false));
        assert_eq!(fills.value(42), 0.0);
    }

    #[test]
    fn switch_fill_takes_two_hundred_ms_and_reverses() {
        let now = Instant::now();
        let mut f = Fills::default();
        assert!(f.step_with(now, Some(1), true, true, |_| 0.20));
        assert!(f.step_with(now + Duration::from_millis(100), Some(1), true, true, |_| 0.20));
        let value = f.value(1);
        assert!(value > 0.0 && value < 2.0);
        assert!(f.step_with(now + Duration::from_millis(100), None, false, true, |_| 0.20));
        assert_eq!(f.value(1), value);
        assert!(!f.step_with(now + Duration::from_millis(301), None, false, true, |_| 0.20));
        assert_eq!(f.value(1), 0.0);
    }

    #[test]
    fn moving_pointer_fades_the_old_fill_and_the_new_one() {
        let now = Instant::now();
        let mut f = Fills::default();
        f.step(now, Some(1), false, false);
        assert!(f.step(now, Some(2), true, true));
        assert_eq!(f.value(1), 1.0);
        assert_eq!(f.value(2), 0.0);
        assert!(!f.step(now + Duration::from_millis(150), Some(2), true, true));
        assert_eq!(f.value(1), 0.0);
        assert_eq!(f.value(2), 2.0);
    }
}
