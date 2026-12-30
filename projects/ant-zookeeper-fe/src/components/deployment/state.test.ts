import assert from "node:assert/strict";
import { test } from "node:test";

import { deployAgeColor, stateColor } from "./state.ts";

const DAY = 24 * 60 * 60 * 1000;
const WEEK = 7 * DAY;

test("a deploy under a week old is the finished green", () => {
  assert.deepEqual(deployAgeColor(0), stateColor("finished"));
  assert.deepEqual(deployAgeColor(WEEK - 1), stateColor("finished"));
});

test("a deploy ages from green through lime to yellow", () => {
  assert.deepEqual(
    [WEEK, 4 * WEEK - 1, 4 * WEEK, 12 * WEEK - 1, 12 * WEEK, 52 * WEEK].map((age) => deployAgeColor(age).bg),
    ["bg-lime-600", "bg-lime-600", "bg-lime-500", "bg-lime-500", "bg-yellow-600", "bg-yellow-600"],
  );
});
