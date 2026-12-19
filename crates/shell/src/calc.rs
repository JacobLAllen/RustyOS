//! Safe calculator expression parser for the Calculator app.

/// Evaluate a basic arithmetic expression with + - * /, parentheses, unary
/// minus, decimals, and a postfix percent operator.
pub fn evaluate(expression: &str) -> Result<f64, String> {
    let chars: Vec<char> = expression.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.is_empty() {
        return Err("Empty expression".to_string());
    }
    let mut parser = Parser { chars, pos: 0 };
    let value = parser.expr()?;
    if parser.pos < parser.chars.len() {
        return Err("Unexpected input".to_string());
    }
    if !value.is_finite() {
        return Err("Result is not finite".to_string());
    }
    Ok(value)
}

/// Format a result without a trailing `.0` for whole numbers.
pub fn format_result(value: f64) -> String {
    if !value.is_finite() {
        return "Error".to_string();
    }
    if value.abs() < 1e-12 {
        return "0".to_string();
    }
    let rounded = (value * 1e9).round() / 1e9;
    if rounded.fract() == 0.0 && rounded.abs() < 1e15 {
        return format!("{rounded:.0}");
    }
    let mut text = format!("{rounded:.9}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Some('-') => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    value *= self.unary()?;
                }
                Some('/') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    if rhs == 0.0 {
                        return Err("Cannot divide by zero".to_string());
                    }
                    value /= rhs;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('-') => {
                self.pos += 1;
                Ok(-self.unary()?)
            }
            Some('+') => {
                self.pos += 1;
                self.unary()
            }
            _ => self.postfix(),
        }
    }

    fn postfix(&mut self) -> Result<f64, String> {
        let mut value = self.primary()?;
        while self.peek() == Some('%') {
            self.pos += 1;
            value /= 100.0;
        }
        Ok(value)
    }

    fn primary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('(') => {
                self.pos += 1;
                let value = self.expr()?;
                if self.peek() != Some(')') {
                    return Err("Missing closing parenthesis".to_string());
                }
                self.pos += 1;
                Ok(value)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() || c == '.' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let text: String = self.chars[start..self.pos].iter().collect();
                text.parse::<f64>()
                    .map_err(|_| "Invalid number".to_string())
            }
            Some(_) => Err("Unexpected input".to_string()),
            None => Err("Incomplete expression".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_and_parentheses() {
        assert_eq!(evaluate("2+3*4"), Ok(14.0));
        assert_eq!(evaluate("(2+3)*4"), Ok(20.0));
        assert_eq!(evaluate("6*7"), Ok(42.0));
        assert_eq!(evaluate("-4+10/2"), Ok(1.0));
    }

    #[test]
    fn decimals_and_percent() {
        assert_eq!(evaluate("1.5*2"), Ok(3.0));
        assert_eq!(evaluate("50%"), Ok(0.5));
        assert_eq!(evaluate("200*10%"), Ok(20.0));
        assert_eq!(format_result(evaluate("1/4").unwrap()), "0.25");
    }

    #[test]
    fn errors_are_clear_and_safe() {
        assert_eq!(evaluate("1/0"), Err("Cannot divide by zero".to_string()));
        assert!(evaluate("2+").is_err());
        assert!(evaluate("(2+3").is_err());
        assert!(evaluate("").is_err());
        assert!(evaluate("abc").is_err());
    }

    #[test]
    fn formatting_trims_trailing_zeros() {
        assert_eq!(format_result(42.0), "42");
        assert_eq!(format_result(-0.0), "0");
        assert_eq!(format_result(3.5000000001), "3.5");
    }
}
