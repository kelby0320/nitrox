//! `display` and `ask`, the operators that reach the person, through the [`Host`].

use super::*;
use crate::host::Unasked;

impl Interp {
    /// `display [VALUE]`, shown as the prompt shows what is left: `Null`, as it ends the chain.
    pub(super) fn display_op(&mut self, operand: Option<Val>, raw: &[&Expr]) -> Result<Val> {
        let v = match (operand, raw.first()) {
            (Some(v), _) => v,
            (None, Some(e)) => self.eval(e)?,
            (None, None) => {
                return Err(EvalError::new(
                    "`display` needs an operand — it works on the value arriving from the left of a pipe",
                ));
            }
        };
        let styled = self.host.styled();
        let text = ops::display(&v, styled);
        self.host.out(&text);
        Ok(Val::NULL)
    }

    /// `ask [PROMPT]`: the line the person types after PROMPT, the operand's or an argument's.
    // TODO(ask-secret): echo off for a password wants a value the shell scrubs.
    pub(super) fn ask_op(&mut self, operand: Option<Val>, raw: &[&Expr]) -> Result<Val> {
        let prompt = match (operand, raw.first()) {
            (Some(v), _) => v,
            (None, Some(e)) => self.eval(e)?,
            (None, None) => Val::str(""),
        };
        let Val::Data(Value::Str(prompt)) = prompt else {
            return Err(EvalError::new("`ask`'s prompt is a string, as in `ask \"Name? \"`"));
        };
        match self.host.ask(&prompt) {
            Ok(line) => Ok(Val::str(line)),
            Err(Unasked::Interrupted) => Err(EvalError::of(INTERRUPTED, "interrupted")),
            Err(Unasked::Ended) => Err(EvalError::new("`ask`: the input ended")),
            Err(Unasked::Closed) => Err(EvalError::new("`ask`: the terminal closed")),
            Err(Unasked::NoTerminal) => Err(EvalError::new("`ask` has no terminal to ask on")),
        }
    }
}
