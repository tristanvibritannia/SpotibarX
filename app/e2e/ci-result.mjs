// Only exact per-test dependency failures are informational. Any assertion, hook failure,
// file timeout, cancellation, missing result, unknown error or child crash blocks CI.
export const BLOCKED = 'CI_WEBVIEW2_INIT_UNAVAILABLE';

export function result(code, output, approved) {
  if (output.includes('CI_E2E_HOOK_FAILED')) return { code: code || 1, blocked: 0 };
  if (code === 0) return { code: 0, blocked: 0 };
  if (code !== 1 || !approved) return { code, blocked: 0 };
  const failures = [...output.matchAll(/^not ok \d+ - .*\r?\n([\s\S]*?)(?=^(?:not ok |ok |# Subtest:|# tests |# suites |# pass |# fail |# cancelled |# skipped |# todo |# duration_ms )|$(?![\s\S]))/gm)];
  const failCount = [...output.matchAll(/^# fail (\d+)\r?$/gm)].map(m => Number(m[1]));
  const cancelled = [...output.matchAll(/^# cancelled (\d+)\r?$/gm)].map(m => Number(m[1]));
  if (failures.length === 0 || failCount.length !== 1 || failCount[0] !== failures.length ||
      cancelled.length !== 1 || cancelled[0] !== 0 ||
      failures.some(m => !/^  error: 'CI_WEBVIEW2_INIT_UNAVAILABLE'\r?$/m.test(m[1]) ||
        !/^  failureType: 'testCodeFailure'\r?$/m.test(m[1]) ||
        !/^  code: 'CI_WEBVIEW2_INIT_UNAVAILABLE'\r?$/m.test(m[1]) || !/^  name: 'WebView2Unavailable'\r?$/m.test(m[1]))) {
    return { code, blocked: 0 };
  }
  return { code: 0, blocked: failures.length };
}
