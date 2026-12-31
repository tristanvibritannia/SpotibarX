import { test } from 'node:test';
import assert from 'node:assert/strict';
import { result } from './ci-result.mjs';
const tap = "TAP version 13\n# Subtest: blocked\nnot ok 1 - blocked\n  ---\n  failureType: 'testCodeFailure'\n  error: 'CI_WEBVIEW2_INIT_UNAVAILABLE'\n  code: 'CI_WEBVIEW2_INIT_UNAVAILABLE'\n  name: 'WebView2Unavailable'\n  ...\n1..1\n# tests 1\n# suites 0\n# pass 0\n# fail 1\n# cancelled 0\n# skipped 0\n# todo 0\n";
test('only an explicitly approved exact dependency failure is informational', () => {
  assert.deepEqual(result(1, tap, true), { code: 0, blocked: 1 });
  assert.equal(result(1, tap, false).code, 1);
  assert.equal(result(1, tap.replace('CI_WEBVIEW2_INIT_UNAVAILABLE', 'a timeout'), true).code, 1);
  assert.equal(result(1, tap.replace('testCodeFailure', 'hookFailed'), true).code, 1);
  assert.equal(result(1, tap.replace('# cancelled 0', '# cancelled 1'), true).code, 1);
  assert.equal(result(1, tap.replace('# fail 1', '# fail 2'), true).code, 1);
  assert.equal(result(2, tap, true).code, 2);
  assert.equal(result(1, '', true).code, 1);
  assert.equal(result(1, tap + '# CI_E2E_HOOK_FAILED\n', true).code, 1);
  assert.equal(result(0, '# CI_E2E_HOOK_FAILED\n', true).code, 1);
});
