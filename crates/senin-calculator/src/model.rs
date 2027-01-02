use std::collections::VecDeque;

pub const KEYS: [char; 20] = [
    'C', '±', '%', '÷', '7', '8', '9', '×', '4', '5', '6', '−', '1', '2', '3', '+', '0', '.', '⌫',
    '=',
];

pub struct Calculator {
    pub history: VecDeque<(String, String)>,
    pub expression: String,
    pub value: String,
    pub pending: Option<(String, char)>,
    repeat: Option<(char, String)>,
    pub waiting: bool,
    done: bool,
}

// Keep the same 14 significant digits on screen and in the next operation.
fn number(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    let rounded = format!("{n:.13e}").parse::<f64>().unwrap();
    if !(1e-6..1e21).contains(&rounded.abs()) {
        format!("{rounded:e}")
    } else {
        rounded.to_string()
    }
}

impl Default for Calculator {
    fn default() -> Self {
        Self {
            value: "0".into(),
            expression: String::new(),
            history: VecDeque::new(),
            pending: None,
            repeat: None,
            waiting: false,
            done: false,
        }
    }
}
impl Calculator {
    fn reset(&mut self) {
        *self = Self {
            history: std::mem::take(&mut self.history),
            ..Self::default()
        };
    }
    pub fn recall(&mut self, index: usize) {
        if let Some((expression, value)) = self.history.get(index).cloned() {
            self.reset();
            self.value = value;
            self.expression = expression;
            self.done = true;
        }
    }
    fn error(&mut self, message: &str) {
        self.reset();
        self.value = "Error".into();
        self.expression = message.into();
    }
    fn calculate(&mut self, left: &str, op: char, right: &str) -> bool {
        let a = left.parse::<f64>().unwrap();
        let b = right.parse::<f64>().unwrap();
        let result = match op {
            '+' => a + b,
            '−' => a - b,
            '×' => a * b,
            '÷' if b == 0. => {
                self.error("Cannot divide by zero");
                return false;
            }
            '÷' => a / b,
            _ => unreachable!(),
        };
        if !result.is_finite() {
            self.error("Out of range");
            return false;
        }
        self.value = number(result);
        self.expression = format!("{left} {op} {right} =");
        self.history
            .push_front((self.expression.clone(), self.value.clone()));
        self.history.truncate(100);
        true
    }
    pub fn input(&mut self, key: char) {
        if self.value == "Error" || key == 'C' {
            self.reset()
        }
        match key {
            '0'..='9' | '.' => {
                if self.done {
                    self.reset()
                }
                if self.waiting {
                    self.value = "0".into();
                    self.waiting = false
                }
                if self.value.contains('e') {
                    return;
                }
                if key == '.' {
                    if !self.value.contains('.') {
                        self.value.push('.')
                    }
                } else if self.value.bytes().filter(u8::is_ascii_digit).count() < 14 {
                    if matches!(self.value.as_str(), "0" | "-0") {
                        self.value.pop();
                    }
                    self.value.push(key);
                }
            }
            '⌫' if !self.waiting => {
                if self.done || self.value.contains('e') {
                    self.reset();
                    return;
                }
                self.value.pop();
                if self.value.is_empty() || self.value == "-" {
                    self.value = "0".into()
                }
            }
            '±' | '%' => {
                if self.done {
                    self.done = false;
                    self.repeat = None;
                    self.expression.clear();
                }
                if self.waiting {
                    self.value = "0".into();
                    self.waiting = false
                }
                if key == '±' {
                    if self.value.starts_with('-') {
                        self.value.remove(0);
                    } else {
                        self.value.insert(0, '-')
                    }
                } else {
                    let factor = match &self.pending {
                        Some((left, '+' | '−')) => left.parse::<f64>().unwrap(),
                        _ => 1.,
                    };
                    let result = self.value.parse::<f64>().unwrap() / 100. * factor;
                    if result.is_finite() {
                        self.value = number(result)
                    } else {
                        self.error("Out of range")
                    }
                }
            }
            '+' | '−' | '×' | '÷' => {
                if let Some((left, op)) = self.pending.take() {
                    if !self.waiting && !self.calculate(&left, op, &self.value.clone()) {
                        return;
                    }
                }
                self.expression = format!("{} {key}", self.value);
                self.pending = Some((self.value.clone(), key));
                self.waiting = true;
                self.done = false;
                self.repeat = None;
            }
            '=' => {
                let (left, op, right) = if let Some((left, op)) = self.pending.take() {
                    (left, op, self.value.clone())
                } else if let Some((op, right)) = self.repeat.take() {
                    (self.value.clone(), op, right)
                } else {
                    return;
                };
                if self.calculate(&left, op, &right) {
                    self.repeat = Some((op, right));
                    self.waiting = false;
                    self.done = true;
                }
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn enter(keys: &str) -> Calculator {
        let mut c = Calculator::default();
        for k in keys.chars() {
            c.input(k)
        }
        c
    }
    #[test]
    fn arithmetic_matches_keypad() {
        for (keys, want) in [
            ("0.1+0.2=", "0.3"),
            ("8÷2×3=", "12"),
            ("200+10%=", "220"),
            ("80−25%=", "60"),
            ("60×5%=", "3"),
            ("4×5==", "100"),
            ("9+×2=", "18"),
            ("±2.3⌫5+3=", "0.5"),
            ("5−8=±", "3"),
            ("5×±2=", "-10"),
            ("1÷3=", "0.33333333333333"),
            ("5÷0=", "Error"),
            ("1÷0=42", "42"),
            ("9C.5..", "0.5"),
        ] {
            assert_eq!(enter(keys).value, want, "{keys}");
        }
    }
    #[test]
    fn clear_keeps_bounded_recallable_history() {
        let mut c = enter("1+1=");
        for _ in 0..105 {
            c.input('=')
        }
        c.input('C');
        assert_eq!(c.history.len(), 100);
        c.recall(1);
        assert_eq!(c.value, "106");
        c.input('3');
        assert_eq!(c.value, "3");
    }
}
