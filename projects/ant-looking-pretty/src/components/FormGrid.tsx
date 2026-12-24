import { PropsWithChildren } from "react";

/**
 * A form's fields, each a label, its input and a message about it: side by side in thirds, or
 * on a phone, where a third is too narrow for a label or an input, one above the other.
 */
export function FormGrid(props: PropsWithChildren) {
  return (
    <div className="grid grid-cols-1 gap-0 sm:grid-cols-3">
      {props.children}
    </div>
  );
}
