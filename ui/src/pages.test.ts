import assert from "node:assert/strict";
import { test } from "node:test";
import { formatPages, normalizeRange, parsePages } from "./pages.ts";

// 엔진의 page_range 테스트와 같은 사례 (번호만 1부터 시작)
test("엔진과 같은 규칙으로 해석한다", () => {
  assert.deepEqual(parsePages("", 3), [1, 2, 3]);
  assert.deepEqual(parsePages("1-2,5", 6), [1, 2, 5]);
  assert.deepEqual(parsePages("4-", 6), [4, 5, 6]);
  assert.deepEqual(parsePages("-2", 6), [1, 2]);
  assert.deepEqual(parsePages("2-99", 3), [2, 3]);
  assert.deepEqual(parsePages("5-", 3), []);
  assert.deepEqual(parsePages(" 5 , 1 - 2 ,, 2", 6), [1, 2, 5]);
  for (const bad of ["0-", "0", "3-1", "a", "1-2-3", "1.5", "1 2", "2-99999999999999999999"]) assert.equal(parsePages(bad, 3), null, bad);
});

test("같은 쪽을 고른 표기는 하나로 모으고 열린 범위는 남긴다", () => {
  assert.equal(normalizeRange("5,1-3", 9), "1-3, 5");
  assert.equal(normalizeRange("8-", 20), "8-");
  assert.equal(normalizeRange("1-", 20), "");
  assert.equal(normalizeRange("1-99", 20), "");
});

test("연속한 쪽을 묶어 쓰고 다시 읽으면 같다", () => {
  assert.equal(formatPages([1, 2, 3, 5, 8, 9]), "1-3, 5, 8-9");
  assert.equal(formatPages([]), "");
  assert.deepEqual(parsePages(formatPages([2, 4, 5, 6]), 9), [2, 4, 5, 6]);
});
