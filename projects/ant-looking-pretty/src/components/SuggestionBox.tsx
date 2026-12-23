"use client";

import { useState } from "react";
import { suggestAnt, webAction } from "../server/posts";
import { useHandle } from "@/utils/useHandle";
import { useRouter } from "next/navigation";
import { Text } from "@/components/Text";

function validator(text: string): { valid: boolean; msg: string } {
  let msg = "";
  if (text.length <= 2) {
    msg = "ant too short!";
  } else if (text.length >= 100) {
    msg = "ant too long!";
  }

  return {
    valid: msg === "",
    msg,
  };
}

export type SuggestionBoxProps = {
  /** Render the page again after a suggestion, like the feed listing them. */
  refreshOnSuggestion?: boolean;
};

export function SuggestionBox(props: SuggestionBoxProps) {
  const [ant, setAnt] = useState("");
  const { refresh } = useRouter();
  const { validMsg, loadingMsg, errorMsg, handle } = useHandle({
    postAction: suggestAnt,
    constructInputData: (val: string) => ({ suggestionContent: val }),
    clearInput: () => setAnt(""),
    inputName: "ant",
    messages: {
      valid: "thanks!",
      error: "error encountered, ant not processed!",
    },
    validator,
  });

  const message = validMsg ? (
    <div>
      <Text color="good">{validMsg}</Text>
    </div>
  ) : errorMsg ? (
    <div>
      <Text color="bad">{errorMsg}</Text>
    </div>
  ) : loadingMsg ? (
    <div>
      <Text color="info">{loadingMsg}</Text>
    </div>
  ) : null;

  return (
    <div>
      <div className="pl-3">
        <Text>have any new ant suggestions?</Text>
      </div>
      <form
        className="flex flex-row flex-wrap pl-2"
        autoComplete="off"
        onSubmit={async (event) => {
          event.preventDefault();
          webAction({
            action: "click",
            targetType: "button",
            target: "submit-ant-suggestion",
          });
          await handle(event);
          if (props.refreshOnSuggestion) refresh();
        }}
      >
        <input
          className="m-1"
          type="text"
          name="ant"
          value={ant}
          onChange={(e) => setAnt(e.target.value)}
        />
        <input type="submit" className="m-1" value="submit ant suggestion" />
      </form>
      <div className="ml-1 pl-3 h-2 mb-4">{message}</div>
    </div>
  );
}
