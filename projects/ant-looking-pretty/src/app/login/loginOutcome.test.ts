import assert from "node:assert/strict";
import { test } from "node:test";

import { loginOutcome } from "./loginOutcome.ts";

test("a 400 shows its field errors and doesn't log in", () => {
  const outcome = loginOutcome({
    __status: 400,
    __type: "ValidationError",
    errors: [
      { field: "method.username", msg: "Username Invalid" },
      { field: "password", msg: "Password Too Short" },
    ],
  });

  assert.equal(outcome.loggedIn, false);
  assert.equal(outcome.usernameMsg, "username invalid");
  assert.equal(outcome.passwordMsg, "password too short");
  assert.deepEqual(outcome.form, { loading: false, success: false, msg: "" });
});

test("a 400 without a known field asks to retry", () => {
  const outcome = loginOutcome({
    __status: 400,
    __type: "ValidationError",
    errors: [{ msg: "something else" }],
  });

  assert.equal(outcome.loggedIn, false);
  assert.deepEqual(outcome.form, {
    loading: false,
    success: false,
    msg: "invalid field, please retry.",
  });
});

test("a 200 logs in", () => {
  const outcome = loginOutcome({ __status: 200, __type: "LoginResponse" });

  assert.equal(outcome.loggedIn, true);
  assert.deepEqual(outcome.form, {
    loading: false,
    success: true,
    msg: "login complete, welcome!",
  });
});

test("a 401 is a wrong username or password", () => {
  const outcome = loginOutcome({
    __status: 401,
    __type: "AccessDenied",
    msg: "access denied.",
  });

  assert.equal(outcome.loggedIn, false);
  assert.equal(
    outcome.form.loading === false && outcome.form.msg,
    "username or password invalid.",
  );
});
