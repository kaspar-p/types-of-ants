import { NewsletterBox } from "./NewsletterBox";
import { SuggestionBox } from "./SuggestionBox";

type InputBannerProps = {
  /** Render the page again after a suggestion, like the feed listing them. */
  refreshOnSuggestion?: boolean;
};

export function InputBanner(props?: InputBannerProps) {
  return (
    <div className="w-full flex flex-row justify-start flex-wrap">
      <SuggestionBox refreshOnSuggestion={props?.refreshOnSuggestion} />
      <NewsletterBox />
    </div>
  );
}
