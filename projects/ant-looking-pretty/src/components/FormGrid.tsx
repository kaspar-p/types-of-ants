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

/**
 * What goes under a form's fields, like its button: as wide as a label and its input beside each
 * other, two thirds, or on a phone, where they're one above the other, the whole width.
 */
export function FormActions(props: PropsWithChildren<{ className?: string }>) {
  return (
    <div className={`w-full sm:w-8/12 ${props.className ?? ""}`}>
      {props.children}
    </div>
  );
}
