// Timing of real debug popup frames on the isolated fixture desktop. No user data.
import { join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { APP_DIR, CLIENT_ID, Driver, launch, resetProfile, until } from './lib/app.mjs';
import { startFakeSpotify, library } from './lib/fake-spotify.mjs';
import { appendFileSync } from 'node:fs';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const fake = await startFakeSpotify({certDir: join(APP_DIR,'..','.tmp','e2e','cert'),clientId:CLIENT_ID});
fake.state.lib = library({playlists:30});
let driver, app;
const report = [];
const say = line => { console.log(line); report.push(line); };
const cpu = () => Number(execFileSync('pwsh.exe',['-NoProfile','-NonInteractive','-Command',`(Get-Process -Id ${app.pid}).TotalProcessorTime.TotalMilliseconds.ToString([Globalization.CultureInfo]::InvariantCulture)`],{encoding:'utf8'}).trim());
const mem = () => execFileSync('pwsh.exe',['-NoProfile','-NonInteractive','-File',join(APP_DIR,'scripts','measure.ps1'),'-ProcessId',String(app.pid)],{encoding:'utf8'}).trim().split(/\r?\n/).at(-1);
function stats(values) {
  const v = values.slice().sort((a,b)=>a-b);
  return v.length ? `${(v.reduce((a,b)=>a+b,0)/v.length).toFixed(2)}/${v[Math.ceil(v.length*.95)-1].toFixed(2)}/${v.at(-1).toFixed(2)}` : 'n/a';
}
async function stage(name, action, wait=450) {
  await sleep(100); const at=app.log.length;
  await action(); await sleep(wait);
  const frames=app.log.slice(at).filter(l=>l.startsWith('motion-frame ')).map(l=>l.slice(13).split(' ').slice(0,6).map(Number));
  // Exclude the first gap: it includes deliberately idle time before the action.
  say(`${name}: frames=${frames.length}; interval mean/p95/max ms=${stats(frames.slice(1).map(f=>f[0]))}; draw+present+bookkeeping mean/p95/max ms=${stats(frames.map(f=>f[1]))}; intermediate popup=${frames.filter(f=>f[2]>0&&f[2]<1).length}; slide=${frames.filter(f=>Math.abs(f[3])>.01).length}`);
}
try {
  driver=await Driver.start(); await resetProfile(driver);
  app=await launch({driver,fake,signedIn:true,settings:{MotionEffects:1,Theme:2,Glass:0},env:{SPOTIBARX_ANIMATIONS:'0',SPOTIBARX_MOTION_PROBE:'1'}});
  await app.waitFor('Playlist 1, 5 songs'); await app.waitStatus(null);
  await app.hide(); await sleep(300);
  say('Hidden before: '+mem());
  const t0=Date.now(), c0=cpu();
  await stage('pop in',()=>driver.cmd('show'));
  await stage('row highlight',async()=>{const c=await app.waitFor('Playlist 1, 5 songs');await driver.cmd('hover-control '+c.id);});
  await stage('scroll',()=>app.wheel(-3));
  await stage('screen slide',()=>app.press('Settings'));
  await stage('appearance',()=>app.press('Appearance'));
  await stage('switch on',async()=>{const c=await app.waitFor('Progress line'); await driver.cmd('mouse-control '+c.id);});
  await stage('switch off',async()=>{const c=await app.waitFor('Progress line'); await driver.cmd('mouse-control '+c.id);});
  await stage('screen back',()=>app.press('Back'));
  await stage('pop out',()=>app.key(27));
  await until(async()=>!(await driver.cmd('tree')).visible,'popup to close');
  const c1=cpu(), elapsed=Date.now()-t0;
  say(`Workload CPU: ${(c1-c0).toFixed(1)} ms in ${elapsed} ms wall (app process only; includes idle intervals)`);
  await driver.cmd('show'); await sleep(450);
  say('Visible after: '+mem());
  const at=app.log.length; await sleep(700);
  say('Settled visible frames over 700 ms: '+app.log.slice(at).filter(l=>l.startsWith('motion-frame ')).length);
  await app.hide(); await sleep(300);
  say('Hidden after: '+mem());
} finally {
  try { await app?.stop(); } finally {if(driver){await resetProfile(driver);driver.stop();}await fake.close();}
  if(process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY,'\n### Motion timing probe\n\n~~~~\n'+report.join('\n')+'\n~~~~\n');
}
