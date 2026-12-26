export type AntOnTheWebError =
  | {
      __status: 400;
      __type: "ValidationError";
      errors: { field?: string; msg: string }[];
    }
  | { __status: 409; __type: "ConflictException"; msg: string }
  | {
      __status: 500;
      __type: "InternalServerError";
      msg: "something went wrong, please retry.";
    }
  | { __status: 401; __type: "AccessDenied"; msg: "access denied." }
  /** A route that needs a login, asked without one: a 401 apart from the route's own refusals. */
  | { __status: 401; __type: "NotLoggedIn" };

/** What a form says when its route needs a login and there's none, as the profile does. */
export const NOT_LOGGED_IN = "seems like you aren't logged in.";

/** Where a two-factor code went, as much of it as someone who knows only the password may see. */
export type MaskedContact =
  { method: "email"; masked: string } | { method: "phone"; lastDigits: string };

export type Release = {
  releaseNumber: number;
  releaseLabel: string;
  createdAt: number;
  createdBy: string;
};

export type AntOnTheWebResponse = { __status: 200 } & (
  | { __type: "LatestReleaseResponse"; release: Release }
  | { __type: "SuggestionResponse" }
  | { __type: "SignupResponse" }
  | { __type: "LoginResponse" }
  | { __type: "LogoutResponse" }
  | { __type: "ChangeUsernameResponse" }
  | { __type: "RemoveContactResponse" }
  | { __type: "PrimaryContactResponse" }
  | { __type: "TwoFactorCodeResponse"; sentTo: MaskedContact | null }
  | {
      __type: "AddPhoneNumberResponse";
      resolution: "added" | "alreadyAdded";
    }
  | { __type: "AddEmailResponse"; resolution: "added" | "alreadyAdded" }
  | { __type: "VerificationAttemptResponse" }
  | { __type: "PasswordResetCodeResponse" }
  | { __type: "PasswordResetSecretResponse"; secret: string }
  | { __type: "PasswordResetResponse" }
  | { __type: "SubscribeNewsletterResponse" }
  | { __type: "WebActionResponse" }
  | { __type: "FavoriteAntResponse"; favoritedAt: string | number }
  | { __type: "UnfavoriteAntResponse" }
);

export type QueryResponse<T extends AntOnTheWebResponse["__type"]> =
  (AntOnTheWebResponse & { __type: T }) | AntOnTheWebError;
