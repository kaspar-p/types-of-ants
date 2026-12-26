import { ContactMethod, contactPlaceholder } from "@/app/login/contactCode";
import { FormGrid } from "@/components/FormGrid";
import { SmsConsent } from "@/components/SmsConsent";
import { Option } from "@/components/Text";
import { ReactNode } from "react";

/**
 * An email or a phone number, whichever the person picks: the pick, the contact and a message
 * about it, in a row of a form, and under a phone number what giving it agrees to.
 */
export function ContactFields(props: {
  method: ContactMethod;
  onMethod: (method: ContactMethod) => void;
  contact: string;
  onContact: (contact: string) => void;
  /** Beside the contact, like why it was turned down. */
  msg: ReactNode;
}) {
  return (
    <>
      <FormGrid>
        <select
          className="m-1"
          name="method"
          value={props.method}
          onChange={(e) => props.onMethod(e.target.value as ContactMethod)}
        >
          <Option value="email">email</Option>
          <Option value="phone">phone</Option>
        </select>
        <input
          className="m-1"
          type="text"
          name="contact"
          autoComplete="off"
          placeholder={contactPlaceholder[props.method]}
          value={props.contact}
          onChange={(e) => props.onContact(e.target.value)}
        />
        <span className="m-1 flex flex-col content-center justify-center">
          {props.msg}
        </span>
      </FormGrid>
      {props.method === "phone" && <SmsConsent />}
    </>
  );
}
