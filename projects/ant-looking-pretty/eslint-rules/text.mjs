import ts from "typescript";

/**
 * The components text is written in, see CLAUDE.md and src/components/Text.tsx. Text anywhere
 * in one, nested in links and bold too, is theirs.
 */
export const TEXT_COMPONENTS = [
  "Text",
  "SmallText",
  "SiteTitle",
  "Title",
  "Heading",
  "Option",
];

function elementName(node) {
  const name = node.openingElement.name;
  return name.type === "JSXIdentifier" ? name.name : null;
}

function insideTextComponent(node) {
  for (let n = node.parent; n; n = n.parent) {
    if (n.type === "JSXElement" && TEXT_COMPONENTS.includes(elementName(n))) {
      return true;
    }
  }
  return false;
}

/** A string or a number, or a union of only those, maybe with nothing (null, false). */
function isText(type) {
  const parts = type.isUnion() ? type.types : [type];
  const nothing =
    ts.TypeFlags.Null |
    ts.TypeFlags.Undefined |
    ts.TypeFlags.Void |
    ts.TypeFlags.BooleanLiteral;
  const text =
    ts.TypeFlags.StringLike | ts.TypeFlags.NumberLike | ts.TypeFlags.BigIntLike;
  const rendered = parts.filter((t) => !(t.flags & nothing));
  return rendered.length > 0 && rendered.every((t) => t.flags & text);
}

/**
 * Text outside the text components: written out, in braces like {"text"}, or from a value like
 * {errorMsg}, which needs the value's type. eslint-plugin-react's jsx-no-literals sees only the
 * first two, and 7.37.5's elementOverrides crashes on a declaration without a value, like a
 * for-of loop's (fixed by its #4044, not yet released).
 */
const noTextOutsideText = {
  meta: {
    type: "problem",
    docs: {
      description: `Text is rendered only inside ${TEXT_COMPONENTS.join(", ")}.`,
    },
    messages: {
      outside:
        "Rendered text must be inside one of {{components}}, see src/components/Text.tsx.",
    },
    schema: [],
  },
  create(context) {
    const services = context.sourceCode.parserServices;
    const checker = services.program.getTypeChecker();
    function report(node) {
      context.report({
        node,
        messageId: "outside",
        data: { components: TEXT_COMPONENTS.join(", ") },
      });
    }
    return {
      JSXText(node) {
        if (node.value.trim() && !insideTextComponent(node)) {
          report(node);
        }
      },
      JSXExpressionContainer(node) {
        const parent = node.parent;
        if (parent.type !== "JSXElement" && parent.type !== "JSXFragment") {
          return;
        }
        if (node.expression.type === "JSXEmptyExpression") {
          return;
        }
        if (insideTextComponent(node)) {
          return;
        }
        const tsNode = services.esTreeNodeToTSNodeMap.get(node.expression);
        if (isText(checker.getTypeAtLocation(tsNode))) {
          report(node);
        }
      },
    };
  },
};

const plugin = {
  rules: { "no-text-outside-text": noTextOutsideText },
};

export default plugin;
