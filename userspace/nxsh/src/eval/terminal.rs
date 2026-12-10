//! `display` and `ask`, the operators that reach the person, through the [`Host`].

use super::*;
use crate::host::Unasked;

impl Interp {
    /// `display [VALUE]`, shown as the prompt shows what is left: `Null`, as it ends the chain.
    pub(super) fn display_op(&mut self, operand: Option<Val>, raw: &[&Expr]) -> Result<Val> {
        let Some(v) = self.one_value("display", operand, raw)? else {
            return Err(EvalError::new(
                "`display` needs an operand — it works on the value arriving from the left of a pipe",
            ));
        };
        let styled = self.host.styled();
        let text = ops::display(&v, styled);
        self.host.out(&text);
        Ok(Val::NULL)
    }

    /// `ask [PROMPT]`: the line the person types after PROMPT, the operand's or an argument's.
    // TODO(ask-secret): echo off for a password wants a value the shell scrubs.
    pub(super) fn ask_op(&mut self, operand: Option<Val>, raw: &[&Expr]) -> Result<Val> {
        let prompt = self.one_value("ask", operand, raw)?.unwrap_or_else(|| Val::str(""));
        let Val::Data(Value::Str(prompt)) = prompt else {
            return Err(EvalError::new("`ask`'s prompt is a string, as in `ask \"Name? \"`"));
        };
        match self.host.ask(&prompt) {
            Ok(line) => Ok(Val::str(line)),
            Err(Unasked::Interrupted) => Err(EvalError::of(INTERRUPTED, "interrupted")),
            Err(Unasked::Ended) => Err(EvalError::new("`ask`: the input ended")),
            // No one is left to answer: the script leaves, past any `catch`, as the prompt does.
            Err(Unasked::Closed) => Err(EvalError::exiting(1)),
            Err(Unasked::NoTerminal) => Err(EvalError::new("`ask` has no terminal to ask on")),
        }
    }

    /// The value an operator of one argument works on: the operand, or its argument, not both.
    // TODO(operator-arity): the other operators of one argument ignore any more.
    fn one_value(&mut self, name: &str, operand: Option<Val>, raw: &[&Expr]) -> Result<Option<Val>> {
        match (operand, raw) {
            (_, [_, _, ..]) => Err(EvalError::new(alloc::format!("`{name}` takes one value, not {}", raw.len()))),
            (Some(_), [_]) => {
                Err(EvalError::new(alloc::format!("`{name}` takes the value piped to it or an argument, not both")))
            }
            (v, []) => Ok(v),
            (None, [e]) => Ok(Some(self.eval(e)?)),
        }
    }
}
