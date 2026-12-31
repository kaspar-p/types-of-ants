#![feature(rustc_private)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_data_structures;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_lint_defs;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use std::sync::{Arc, Mutex};

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::sym;
use clippy_utils::ty::implements_trait;
use rustc_ast::{FormatArgsPiece, FormatTrait};
use rustc_data_structures::fx::FxHashMap;
use rustc_hir::{Expr, ExprKind};
use rustc_lint::{EarlyContext, EarlyLintPass, LateContext, LateLintPass, LintStore};
use rustc_lint_defs::{declare_lint, impl_lint_pass};
use rustc_middle::ty::{self, Ty};
use rustc_session::Session;
use rustc_span::hygiene::{ExpnKind, MacroKind};
use rustc_span::{BytePos, Span, SyntaxContext};

dylint_linting::dylint_library!();

declare_lint! {
    /// ### What it does
    ///
    /// Refuses an error printed with `Display`: in a format string, like `{e}`, or with
    /// `to_string()`.
    ///
    /// ### Why is this bad?
    ///
    /// `Display` prints the outermost message alone. ANT-ERR-028 logged "enable unit file
    /// <path>" for weeks, without the D-Bus error that said why.
    ///
    /// ### Example
    ///
    /// ```rust,ignore
    /// error!("ANT-ERR-028: Failed to ensure the slice exists: {e}");
    /// ```
    ///
    /// Use instead, for an `anyhow::Error`:
    ///
    /// ```rust,ignore
    /// error!("ANT-ERR-028: Failed to ensure the slice exists: {e:#}");
    /// ```
    ///
    /// and for any other error:
    ///
    /// ```rust,ignore
    /// error!("ANT-ERR-189: running pg_dump: {}", ant_library::errors::chain(&e));
    /// ```
    ///
    /// Code that means to print one error alone, like `chain` itself, casts it to
    /// `&dyn Display` first.
    pub ERROR_WITHOUT_CAUSES,
    Deny,
    "an error printed with Display, which drops its causes"
}

#[unsafe(no_mangle)]
pub fn register_lints(_: &Session, lint_store: &mut LintStore) {
    lint_store.register_lints(&[ERROR_WITHOUT_CAUSES]);
    let displayed = Displayed::default();
    let collected = displayed.clone();
    lint_store.register_early_lint_pass(Box::new(move || {
        Box::new(CollectDisplayed {
            displayed: collected.clone(),
        })
    }));
    lint_store.register_late_lint_pass(Box::new(move |_| {
        Box::new(ErrorWithoutCauses {
            displayed: displayed.clone(),
        })
    }));
}

/// A span as both the AST and the HIR give it: lowering gives HIR spans a parent.
type SpanKey = (BytePos, BytePos, SyntaxContext);

fn key(span: Span) -> SpanKey {
    let data = span.data();
    (data.lo, data.hi, data.ctxt)
}

/// Every `format_args!` argument printed with `Display`, and whether one of its placeholders lacks
/// `#`. The HIR has format strings as an encoded template, so the flags are read from the AST.
#[derive(Clone, Default)]
struct Displayed(Arc<Mutex<FxHashMap<SpanKey, bool>>>);

struct CollectDisplayed {
    displayed: Displayed,
}

impl_lint_pass!(CollectDisplayed => []);

impl EarlyLintPass for CollectDisplayed {
    fn check_expr(&mut self, _: &EarlyContext<'_>, expr: &rustc_ast::Expr) {
        let rustc_ast::ExprKind::FormatArgs(args) = &expr.kind else {
            return;
        };
        if generated(expr.span) {
            return;
        }
        let mut displayed = self.displayed.0.lock().unwrap();
        for piece in &args.template {
            if let FormatArgsPiece::Placeholder(placeholder) = piece
                && placeholder.format_trait == FormatTrait::Display
                && let Ok(index) = placeholder.argument.index
                && let Some(argument) = args.arguments.all_args().get(index)
            {
                let plain = !placeholder.format_options.alternate;
                *displayed.entry(key(argument.expr.span)).or_default() |= plain;
            }
        }
    }
}

/// Written by a derive or attribute macro, like thiserror's `Display`, not by us.
fn generated(span: Span) -> bool {
    span.macro_backtrace().any(|expn| {
        matches!(
            expn.kind,
            ExpnKind::Macro(MacroKind::Derive | MacroKind::Attr, _)
        )
    })
}

struct ErrorWithoutCauses {
    displayed: Displayed,
}

impl_lint_pass!(ErrorWithoutCauses => [ERROR_WITHOUT_CAUSES]);

enum ErrorKind {
    Anyhow,
    Std,
}

fn error_kind<'tcx>(cx: &LateContext<'tcx>, ty: Ty<'tcx>) -> Option<ErrorKind> {
    let ty = ty.peel_refs();
    if let ty::Adt(def, _) = ty.kind()
        && cx.tcx.def_path_str(def.did()) == "anyhow::Error"
    {
        return Some(ErrorKind::Anyhow);
    }
    let error = cx.tcx.get_diagnostic_item(sym::Error)?;
    // `Box<dyn Error>` is no `Error` itself, but prints the one it holds.
    let ty = ty.boxed_ty().unwrap_or(ty);
    implements_trait(cx, ty, error, &[]).then_some(ErrorKind::Std)
}

fn lint(cx: &LateContext<'_>, span: Span, kind: &ErrorKind) {
    let help = match kind {
        ErrorKind::Anyhow => "print it with `{:#}`, which prints its causes",
        ErrorKind::Std => "print it with `ant_library::errors::chain(&e)`, which prints its causes",
    };
    span_lint_and_help(
        cx,
        ERROR_WITHOUT_CAUSES,
        span,
        "this prints the error without its causes",
        None,
        help,
    );
}

impl<'tcx> LateLintPass<'tcx> for ErrorWithoutCauses {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if let ExprKind::MethodCall(_, receiver, [], _) = expr.kind
            && let Some(method) = cx.typeck_results().type_dependent_def_id(expr.hir_id)
            && cx.tcx.is_diagnostic_item(sym::to_string_method, method)
            && !generated(expr.span)
            && let Some(kind) = error_kind(cx, cx.typeck_results().expr_ty(receiver))
        {
            lint(cx, expr.span, &kind);
            return;
        }

        let span = key(expr.span);
        let Some(plain) = self.displayed.0.lock().unwrap().get(&span).copied() else {
            return;
        };
        let Some(kind) = error_kind(cx, cx.typeck_results().expr_ty(expr)) else {
            return;
        };
        if matches!(kind, ErrorKind::Anyhow) && !plain {
            return;
        }
        // Lowering wraps the argument in a borrow with its span: report it once.
        self.displayed.0.lock().unwrap().remove(&span);
        lint(cx, expr.span, &kind);
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test_examples(env!("CARGO_PKG_NAME"));
}
