import type { QueryResponse } from "../../server/rpc.ts";

export type LoginForm =
  { loading: false; success: boolean; msg: string } | { loading: true };

/** What the login form shows after an attempt, and whether it goes on to two-factor. */
export type LoginOutcome = {
  form: LoginForm;
  loggedIn: boolean;
  usernameMsg?: string;
  passwordMsg?: string;
};

export function loginOutcome(
  response: QueryResponse<"LoginResponse">,
): LoginOutcome {
  switch (response.__status) {
    case 500: {
      return {
        form: { loading: false, success: false, msg: response.msg },
        loggedIn: false,
      };
    }
    case 401: {
      return {
        form: {
          loading: false,
          success: false,
          msg: "username or password invalid.",
        },
        loggedIn: false,
      };
    }
    case 409: {
      return {
        form: { loading: false, success: false, msg: response.msg },
        loggedIn: false,
      };
    }
    case 400: {
      // Each field's error shows next to it, anything else above the form.
      const outcome: LoginOutcome = {
        form: { loading: false, success: false, msg: "" },
        loggedIn: false,
      };
      for (const error of response.errors) {
        switch (error.field) {
          case "method.email":
          case "method.username":
          case "method.phone": {
            outcome.usernameMsg = error.msg.toLowerCase();
            break;
          }
          case "password": {
            outcome.passwordMsg = error.msg.toLowerCase();
            break;
          }
          default: {
            outcome.form = {
              loading: false,
              success: false,
              msg: "invalid field, please retry.",
            };
            break;
          }
        }
      }
      return outcome;
    }
    case 200: {
      return {
        form: {
          loading: false,
          success: true,
          msg: "login complete, welcome!",
        },
        loggedIn: true,
      };
    }
  }
}
