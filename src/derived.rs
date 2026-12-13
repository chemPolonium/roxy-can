//! Derived channels: one expression over other signals, sampled on the bus
//! timeline by the core. The grammar matches the web editor: numbers,
//! `[signal]` / `[Bus:signal]` references, `+ - * /`, comparisons, and
//! `abs` / `sqrt` / `min` / `max`.
use serde::{Deserialize, Serialize};

/// One reference the editor resolved when the definition was saved: the text
/// as it appears inside `[...]` and the exact series key it named. Pinning the
/// key here keeps the core's choice identical to the editor's, even when a
/// second bus later carries a signal with the same name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DerivedSource {
    pub name: String,
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DerivedDef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub unit: String,
    pub expression: String,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "bandSetId")]
    pub band_set_id: Option<String>,
    /// State observer bands. Empty means no bands; legacy `cuts`/`names`
    /// are converted on load.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bands: Vec<crate::band::Band>,
    /// Legacy state band cuts, ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<f64>,
    /// Legacy one name per band.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// Reference text -> series key, resolved by the editor against the chart
    /// it was watching. Older projects have none and fall back to name
    /// resolution in the core.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<DerivedSource>,
}

impl DerivedDef {
    pub fn has_rule(&self) -> bool {
        !self.bands.is_empty() || !self.cuts.is_empty()
    }

    pub fn state_bands(&self) -> Vec<crate::band::Band> {
        if !self.bands.is_empty() {
            self.bands.clone()
        } else {
            crate::band::from_cuts(&self.cuts, &[], &self.names)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Gt,
    Lt,
    Ge,
    Le,
    Eq,
    Ne,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Ref(String),
    Neg(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

/// The values a derived expression reads. `samples` is inclusive and oldest
/// first; window functions use it to look back without making the evaluator
/// stateful.
pub trait DerivedValueSource {
    fn value_at(&self, name: &str, t_us: u64) -> Option<f64>;
    fn samples(&self, name: &str, from_us: u64, to_us: u64) -> Vec<(u64, f64)>;
}

/// The one stateful function a definition may use. `last_t_us` is the last
/// output instant; a backwards timestamp resets rather than integrating twice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DerivedState {
    last_t_us: Option<u64>,
    last_value: f64,
    accum: f64,
    lowpass: f64,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Ref(String),
    Name(String),
    Op(Op),
    LParen,
    RParen,
    Comma,
    End,
}

fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let pair = source.get(i..i + 2).unwrap_or("");
        let op = match pair {
            ">=" => Some(Op::Ge),
            "<=" => Some(Op::Le),
            "==" => Some(Op::Eq),
            "!=" => Some(Op::Ne),
            _ => None,
        };
        if let Some(op) = op {
            out.push(Token::Op(op));
            i += 2;
            continue;
        }
        let single = match ch {
            '+' => Some(Op::Add),
            '-' => Some(Op::Sub),
            '*' => Some(Op::Mul),
            '/' => Some(Op::Div),
            '>' => Some(Op::Gt),
            '<' => Some(Op::Lt),
            _ => None,
        };
        if let Some(op) = single {
            out.push(Token::Op(op));
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                out.push(Token::LParen);
                i += 1;
                continue;
            }
            ')' => {
                out.push(Token::RParen);
                i += 1;
                continue;
            }
            ',' => {
                out.push(Token::Comma);
                i += 1;
                continue;
            }
            '[' => {
                let Some(end) = source[i + 1..].find(']') else {
                    return Err("missing ]".to_string());
                };
                let name = source[i + 1..i + 1 + end].trim();
                if name.is_empty() {
                    return Err("empty [signal]".to_string());
                }
                out.push(Token::Ref(name.to_string()));
                i += end + 2;
                continue;
            }
            _ => {}
        }
        if ch.is_ascii_digit() || ch == '.' {
            let start = i;
            let mut digits = 0usize;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                digits += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    digits += 1;
                }
            }
            if digits == 0 {
                return Err(format!("unexpected '{ch}'"));
            }
            let text = &source[start..i];
            let value = text
                .parse::<f64>()
                .map_err(|_| format!("invalid number '{text}'"))?;
            out.push(Token::Num(value));
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < bytes.len()
                && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_')
            {
                i += 1;
            }
            out.push(Token::Name(source[start..i].to_string()));
            continue;
        }
        return Err(format!("unexpected '{ch}'"));
    }
    out.push(Token::End);
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn take(&mut self, expected: Token) -> Result<(), String> {
        if self.peek() == &expected {
            self.index += 1;
            Ok(())
        } else {
            Err(format!("expected {expected:?}"))
        }
    }

    fn parse(mut self) -> Result<Expr, String> {
        let node = self.expression()?;
        if self.peek() != &Token::End {
            return Err("unexpected trailing input".to_string());
        }
        Ok(node)
    }

    fn expression(&mut self) -> Result<Expr, String> {
        let mut node = self.additive()?;
        while let Token::Op(op @ (Op::Gt | Op::Lt | Op::Ge | Op::Le | Op::Eq | Op::Ne)) =
            self.peek()
        {
            let op = *op;
            self.index += 1;
            node = Expr::Binary(op, Box::new(node), Box::new(self.additive()?));
        }
        Ok(node)
    }

    fn additive(&mut self) -> Result<Expr, String> {
        let mut node = self.term()?;
        while let Token::Op(op @ (Op::Add | Op::Sub)) = self.peek() {
            let op = *op;
            self.index += 1;
            node = Expr::Binary(op, Box::new(node), Box::new(self.term()?));
        }
        Ok(node)
    }

    fn term(&mut self) -> Result<Expr, String> {
        let mut node = self.factor()?;
        while let Token::Op(op @ (Op::Mul | Op::Div)) = self.peek() {
            let op = *op;
            self.index += 1;
            node = Expr::Binary(op, Box::new(node), Box::new(self.factor()?));
        }
        Ok(node)
    }

    fn factor(&mut self) -> Result<Expr, String> {
        match self.peek().clone() {
            Token::Op(Op::Sub) => {
                self.index += 1;
                Ok(Expr::Neg(Box::new(self.factor()?)))
            }
            Token::Num(value) => {
                self.index += 1;
                Ok(Expr::Num(value))
            }
            Token::Ref(name) => {
                self.index += 1;
                Ok(Expr::Ref(name))
            }
            Token::LParen => {
                self.index += 1;
                let node = self.expression()?;
                self.take(Token::RParen)?;
                Ok(node)
            }
            Token::Name(name) => {
                self.index += 1;
                self.take(Token::LParen)?;
                let mut args = Vec::new();
                if self.peek() != &Token::RParen {
                    args.push(self.expression()?);
                    while self.peek() == &Token::Comma {
                        self.index += 1;
                        args.push(self.expression()?);
                    }
                }
                self.take(Token::RParen)?;
                Ok(Expr::Call(name, args))
            }
            _ => Err("expected a value".to_string()),
        }
    }
}

fn check_calls(expr: &Expr) -> Result<(), String> {
    match expr {
        Expr::Call(name, args) => {
            match name.as_str() {
                "moving_avg" | "moving_min" | "moving_max" | "moving_rms" | "slope" => {
                    if args.len() != 2 {
                        return Err(format!("{name}() takes a [signal] and a window in seconds"));
                    }
                    if !matches!(args[0], Expr::Ref(_)) {
                        return Err(format!("{name}() needs a direct [signal] reference"));
                    }
                    match args[1] {
                        Expr::Num(window) if window > 0.0 && window.is_finite() => {}
                        _ => {
                            return Err(format!(
                                "{name}() window must be a positive number of seconds"
                            ));
                        }
                    }
                }
                "integral" => match args.len() {
                    1 => {
                        if !matches!(args[0], Expr::Ref(_)) {
                            return Err("integral() needs a direct [signal] reference".to_string());
                        }
                    }
                    2 => {
                        if !matches!(args[0], Expr::Ref(_)) {
                            return Err("integral() needs a direct [signal] reference".to_string());
                        }
                        match args[1] {
                            Expr::Num(window) if window > 0.0 && window.is_finite() => {}
                            _ => {
                                return Err(
                                    "integral() window must be a positive number of seconds"
                                        .to_string(),
                                );
                            }
                        }
                    }
                    _ => {
                        return Err(
                            "integral() takes [signal] or [signal] and a window in seconds"
                                .to_string(),
                        );
                    }
                },
                "lowpass" => {
                    if args.len() != 2 {
                        return Err(
                            "lowpass() takes a [signal] and a time constant in seconds".to_string()
                        );
                    }
                    if !matches!(args[0], Expr::Ref(_)) {
                        return Err("lowpass() needs a direct [signal] reference".to_string());
                    }
                    match args[1] {
                        Expr::Num(tau) if tau > 0.0 && tau.is_finite() => {}
                        _ => {
                            return Err(
                                "lowpass() time constant must be a positive number of seconds"
                                    .to_string(),
                            );
                        }
                    }
                }
                "abs" | "sqrt" | "round" | "floor" | "ceil" | "sign" | "log" | "log10" | "exp" => {
                    if args.len() != 1 {
                        return Err(format!("{name}() takes one argument"));
                    }
                }
                "pow" | "mod" | "atan2" => {
                    if args.len() != 2 {
                        return Err(format!("{name}() takes two arguments"));
                    }
                }
                "clamp" => {
                    if args.len() != 3 {
                        return Err("clamp() takes three arguments".to_string());
                    }
                }
                "min" | "max" => {
                    if args.is_empty() {
                        return Err(format!("{name}() takes arguments"));
                    }
                }
                _ => return Err(format!("unknown function {name}()")),
            }
            for arg in args {
                check_calls(arg)?;
            }
            Ok(())
        }
        Expr::Neg(value) => check_calls(value),
        Expr::Binary(_, left, right) => {
            check_calls(left)?;
            check_calls(right)
        }
        Expr::Num(_) | Expr::Ref(_) => Ok(()),
    }
}

fn collect_refs<'a>(expr: &'a Expr, out: &mut Vec<&'a str>) {
    match expr {
        Expr::Ref(name) => {
            if !out.contains(&name.as_str()) {
                out.push(name);
            }
        }
        Expr::Neg(value) => collect_refs(value, out),
        Expr::Binary(_, left, right) => {
            collect_refs(left, out);
            collect_refs(right, out);
        }
        Expr::Call(_, args) => {
            for arg in args {
                collect_refs(arg, out);
            }
        }
        Expr::Num(_) => {}
    }
}

pub fn references(expr: &Expr) -> Vec<&str> {
    let mut out = Vec::new();
    collect_refs(expr, &mut out);
    out
}

fn count_stateful(expr: &Expr) -> usize {
    match expr {
        Expr::Call(name, args) => {
            let own = usize::from(name == "lowpass" || (name == "integral" && args.len() == 1));
            own + args.iter().map(count_stateful).sum::<usize>()
        }
        Expr::Neg(value) => count_stateful(value),
        Expr::Binary(_, left, right) => count_stateful(left) + count_stateful(right),
        Expr::Num(_) | Expr::Ref(_) => 0,
    }
}

/// Parses and validates one expression. A definition has to reference at
/// least one signal; a constant lane would just be a line at a value.
pub fn parse(source: &str) -> Result<Expr, String> {
    let expr = Parser {
        tokens: tokenize(source)?,
        index: 0,
    }
    .parse()?;
    check_calls(&expr)?;
    if references(&expr).is_empty() {
        return Err("reference at least one [signal]".to_string());
    }
    if count_stateful(&expr) > 1 {
        return Err(
            "use at most one integral()/lowpass() per derived signal; chain derived signals instead"
                .to_string(),
        );
    }
    Ok(expr)
}

/// Rounds half away from zero, matching the browser evaluator. `f64::round`
/// and JavaScript's `Math.round` disagree for negative halves.
fn round_half_away(value: f64) -> f64 {
    if value >= 0.0 {
        (value + 0.5).floor()
    } else {
        (value - 0.5).ceil()
    }
}

fn sign(value: f64) -> f64 {
    if value > 0.0 {
        1.0
    } else if value < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn window_call(name: &str) -> bool {
    matches!(
        name,
        "moving_avg" | "moving_min" | "moving_max" | "moving_rms" | "integral" | "slope"
    )
}

fn window_args(args: &[Expr]) -> Option<(&str, f64)> {
    let Expr::Ref(name) = args.first()? else {
        return None;
    };
    let Expr::Num(window) = args.get(1)? else {
        return None;
    };
    (*window > 0.0 && window.is_finite()).then_some((name.as_str(), *window))
}

fn window_value(name: &str, points: &[(u64, f64)]) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    match name {
        "moving_avg" => Some(points.iter().map(|(_, v)| *v).sum::<f64>() / points.len() as f64),
        "moving_min" => Some(points.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min)),
        "moving_max" => Some(
            points
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::NEG_INFINITY, f64::max),
        ),
        "moving_rms" => {
            Some((points.iter().map(|(_, v)| v * v).sum::<f64>() / points.len() as f64).sqrt())
        }
        "integral" => {
            if points.len() < 2 {
                return Some(0.0);
            }
            let area: f64 = points
                .windows(2)
                .map(|pair| {
                    let dt = (pair[1].0.saturating_sub(pair[0].0)) as f64 / 1_000_000.0;
                    (pair[0].1 + pair[1].1) * 0.5 * dt
                })
                .sum();
            Some(area)
        }
        "slope" => {
            if points.len() < 2 {
                return None;
            }
            let x0 = points[0].0 as f64 / 1_000_000.0;
            let n = points.len() as f64;
            let mean_x = points
                .iter()
                .map(|(t, _)| *t as f64 / 1_000_000.0 - x0)
                .sum::<f64>()
                / n;
            let mean_y = points.iter().map(|(_, v)| *v).sum::<f64>() / n;
            let mut cov = 0.0;
            let mut var = 0.0;
            for (t, v) in points {
                let x = *t as f64 / 1_000_000.0 - x0 - mean_x;
                let y = v - mean_y;
                cov += x * y;
                var += x * x;
            }
            if var == 0.0 {
                return Some(0.0);
            }
            Some(cov / var)
        }
        _ => None,
    }
}

fn integral_step(state: &mut DerivedState, t_us: u64, value: f64) -> f64 {
    match state.last_t_us {
        None => {
            state.last_t_us = Some(t_us);
            state.last_value = value;
            0.0
        }
        Some(last) if t_us < last => {
            state.last_t_us = Some(t_us);
            state.last_value = value;
            state.accum = 0.0;
            0.0
        }
        Some(last) if t_us == last => state.accum,
        Some(last) => {
            let dt = (t_us - last) as f64 / 1_000_000.0;
            state.accum += (state.last_value + value) * 0.5 * dt;
            state.last_t_us = Some(t_us);
            state.last_value = value;
            state.accum
        }
    }
}

fn lowpass_step(state: &mut DerivedState, t_us: u64, value: f64, tau_s: f64) -> f64 {
    match state.last_t_us {
        None => {
            state.last_t_us = Some(t_us);
            state.lowpass = value;
            value
        }
        Some(last) if t_us < last => {
            state.last_t_us = Some(t_us);
            state.lowpass = value;
            value
        }
        Some(last) if t_us == last => state.lowpass,
        Some(last) => {
            let dt = (t_us - last) as f64 / 1_000_000.0;
            let alpha = dt / (tau_s + dt);
            state.lowpass += alpha * (value - state.lowpass);
            state.last_t_us = Some(t_us);
            state.lowpass
        }
    }
}

/// Evaluates against the values the caller resolves for each reference
/// text. This test-only wrapper starts from empty state; callers that keep a
/// cumulative `integral()` or `lowpass()` across samples must use
/// [`eval_with_state`].
#[cfg(test)]
pub fn eval(expr: &Expr, t_us: u64, source: &impl DerivedValueSource) -> Option<f64> {
    let mut state = DerivedState::default();
    eval_with_state(expr, t_us, source, &mut state)
}

/// Evaluates one derived sample while carrying the stateful functions'
/// accumulators. Call this for one definition in ascending time order.
pub fn eval_with_state(
    expr: &Expr,
    t_us: u64,
    source: &impl DerivedValueSource,
    state: &mut DerivedState,
) -> Option<f64> {
    let result = match expr {
        Expr::Num(value) => *value,
        Expr::Ref(name) => source.value_at(name, t_us)?,
        Expr::Neg(inner) => -eval_with_state(inner, t_us, source, state)?,
        Expr::Call(name, args) => {
            if name == "integral" && args.len() == 1 {
                let Expr::Ref(signal) = &args[0] else {
                    return None;
                };
                let value = source.value_at(signal, t_us)?;
                let next = integral_step(state, t_us, value);
                return next.is_finite().then_some(next);
            }
            if name == "lowpass" && args.len() == 2 {
                let Expr::Ref(signal) = &args[0] else {
                    return None;
                };
                let Expr::Num(tau) = &args[1] else {
                    return None;
                };
                if *tau <= 0.0 {
                    return None;
                }
                let value = source.value_at(signal, t_us)?;
                let next = lowpass_step(state, t_us, value, *tau);
                return next.is_finite().then_some(next);
            }
            if window_call(name) {
                let (signal, window_s) = window_args(args)?;
                let from = t_us.saturating_sub((window_s * 1_000_000.0).round() as u64);
                let points = source.samples(signal, from, t_us);
                let value = window_value(name, &points)?;
                return value.is_finite().then_some(value);
            }
            let values: Vec<f64> = args
                .iter()
                .map(|arg| eval_with_state(arg, t_us, source, state))
                .collect::<Option<Vec<_>>>()?;
            match name.as_str() {
                "abs" => values[0].abs(),
                "sqrt" if values[0] >= 0.0 => values[0].sqrt(),
                "round" => round_half_away(values[0]),
                "floor" => values[0].floor(),
                "ceil" => values[0].ceil(),
                "sign" => sign(values[0]),
                "clamp" => values[0].max(values[1]).min(values[2]),
                "pow" => values[0].powf(values[1]),
                "log" if values[0] > 0.0 => values[0].ln(),
                "log10" if values[0] > 0.0 => values[0].log10(),
                "exp" => values[0].exp(),
                "mod" if values[1] != 0.0 => values[0] % values[1],
                "atan2" => values[0].atan2(values[1]),
                "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
                "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                _ => return None,
            }
        }
        Expr::Binary(op, left, right) => {
            let left = eval_with_state(left, t_us, source, state)?;
            let right = eval_with_state(right, t_us, source, state)?;
            match op {
                Op::Add => left + right,
                Op::Sub => left - right,
                Op::Mul => left * right,
                Op::Div if right != 0.0 => left / right,
                Op::Div => return None,
                Op::Gt => (left > right) as i32 as f64,
                Op::Lt => (left < right) as i32 as f64,
                Op::Ge => (left >= right) as i32 as f64,
                Op::Le => (left <= right) as i32 as f64,
                Op::Eq => (left == right) as i32 as f64,
                Op::Ne => (left != right) as i32 as f64,
            }
        }
    };
    result.is_finite().then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FlatSource<'a>(&'a [(&'a str, f64)]);

    impl DerivedValueSource for FlatSource<'_> {
        fn value_at(&self, name: &str, _t_us: u64) -> Option<f64> {
            self.0
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, value)| *value)
        }

        fn samples(&self, name: &str, _from_us: u64, _to_us: u64) -> Vec<(u64, f64)> {
            self.value_at(name, 0)
                .map(|value| vec![(0, value)])
                .unwrap_or_default()
        }
    }

    struct PointsSource<'a>(&'a [(&'a str, Vec<(u64, f64)>)]);

    impl DerivedValueSource for PointsSource<'_> {
        fn value_at(&self, name: &str, t_us: u64) -> Option<f64> {
            self.0
                .iter()
                .find(|(candidate, _)| *candidate == name)?
                .1
                .iter()
                .rev()
                .find(|(t, _)| *t <= t_us)
                .map(|(_, value)| *value)
        }

        fn samples(&self, name: &str, from_us: u64, to_us: u64) -> Vec<(u64, f64)> {
            let Some((_, points)) = self.0.iter().find(|(candidate, _)| *candidate == name) else {
                return Vec::new();
            };
            points
                .iter()
                .filter(|(t, _)| *t >= from_us && *t <= to_us)
                .copied()
                .collect()
        }
    }

    fn run(source: &str, values: &[(&str, f64)]) -> Option<f64> {
        let expr = parse(source).expect("expression parses");
        eval(&expr, 0, &FlatSource(values))
    }

    fn run_at(source: &str, t_us: u64, series: &[(&str, Vec<(u64, f64)>)]) -> Option<f64> {
        let expr = parse(source).expect("expression parses");
        eval(&expr, t_us, &PointsSource(series))
    }

    #[test]
    fn arithmetic_and_operators_use_the_web_grammar() {
        assert_eq!(run("[A] + 2 * [B]", &[("A", 1.0), ("B", 3.0)]), Some(7.0));
        assert_eq!(run("-[A] / 4", &[("A", 10.0)]), Some(-2.5));
        assert_eq!(run("[A] > 1.5", &[("A", 2.0)]), Some(1.0));
        assert_eq!(run("[A] != 2", &[("A", 2.0)]), Some(0.0));
    }

    #[test]
    fn calls_and_failures_drop_the_sample() {
        assert_eq!(
            run("max([A], [B], 5)", &[("A", 1.0), ("B", 4.0)]),
            Some(5.0)
        );
        assert_eq!(run("sqrt([A])", &[("A", 9.0)]), Some(3.0));
        assert_eq!(run("sqrt([A])", &[("A", -1.0)]), None);
        assert_eq!(run("[A] / [B]", &[("A", 1.0), ("B", 0.0)]), None);
        assert_eq!(run("[A] / [B]", &[("A", 1.0)]), None);
    }

    #[test]
    fn stateless_math_functions_match_the_web_grammar() {
        assert_eq!(run("clamp([A], 0, 10)", &[("A", 42.0)]), Some(10.0));
        assert_eq!(run("clamp([A], 0, 10)", &[("A", -3.0)]), Some(0.0));
        assert_eq!(run("round([A])", &[("A", 2.5)]), Some(3.0));
        assert_eq!(run("round([A])", &[("A", -2.5)]), Some(-3.0));
        assert_eq!(run("floor([A])", &[("A", -2.5)]), Some(-3.0));
        assert_eq!(run("ceil([A])", &[("A", -2.5)]), Some(-2.0));
        assert_eq!(run("sign([A])", &[("A", -4.0)]), Some(-1.0));
        assert_eq!(run("sign([A])", &[("A", 0.0)]), Some(0.0));
        assert_eq!(run("pow([A], 3)", &[("A", 2.0)]), Some(8.0));
        assert_eq!(run("mod([A], 4)", &[("A", 7.0)]), Some(3.0));
        assert_eq!(run("mod([A], 4)", &[("A", -7.0)]), Some(-3.0));
        assert_eq!(run("log([A])", &[("A", std::f64::consts::E)]), Some(1.0));
        assert_eq!(run("log10([A])", &[("A", 100.0)]), Some(2.0));
        assert_eq!(run("exp([A])", &[("A", 0.0)]), Some(1.0));
        assert_eq!(run("log([A])", &[("A", 0.0)]), None);
        assert_eq!(run("mod([A], [B])", &[("A", 1.0), ("B", 0.0)]), None);
        assert!(parse("clamp([A], 0)").is_err());
        assert!(parse("pow([A])").is_err());
    }

    #[test]
    fn window_functions_read_a_trailing_window() {
        let points = vec![
            (0, 0.0),
            (250_000, 10.0),
            (500_000, 20.0),
            (750_000, 30.0),
            (1_000_000, 40.0),
        ];
        let series = [("A", points)];
        assert_eq!(run_at("moving_avg([A], 1)", 1_000_000, &series), Some(20.0));
        assert_eq!(
            run_at("moving_avg([A], 0.5)", 1_000_000, &series),
            Some(30.0)
        );
        assert_eq!(run_at("moving_min([A], 1)", 1_000_000, &series), Some(0.0));
        assert_eq!(run_at("moving_max([A], 1)", 1_000_000, &series), Some(40.0));
        let rms = run_at("moving_rms([A], 1)", 1_000_000, &series).unwrap();
        assert!((rms - 600.0_f64.sqrt()).abs() < 1e-9);
        assert_eq!(run_at("integral([A], 1)", 1_000_000, &series), Some(20.0));
        assert_eq!(run_at("integral([A], 0.5)", 1_000_000, &series), Some(15.0));
        assert_eq!(run_at("slope([A], 1)", 1_000_000, &series), Some(40.0));
        assert_eq!(run_at("slope([A], 1)", 0, &series), None);
    }

    #[test]
    fn window_calls_need_a_signal_and_a_positive_second_window() {
        assert!(parse("moving_avg([A])").is_err());
        assert!(parse("moving_avg([A] + 1, 0.5)").is_err());
        assert!(parse("moving_avg([A], 0)").is_err());
        assert!(parse("moving_avg([A], [B])").is_err());
        assert!(parse("moving_avg([A], 0.5)").is_ok());
    }

    #[test]
    fn cumulative_integral_and_lowpass_keep_state() {
        let series = [("A", vec![(0, 0.0), (500_000, 10.0), (1_000_000, 20.0)])];
        let source = PointsSource(&series);

        let integral = parse("integral([A])").unwrap();
        let mut state = DerivedState::default();
        assert_eq!(
            eval_with_state(&integral, 0, &source, &mut state),
            Some(0.0)
        );
        assert_eq!(
            eval_with_state(&integral, 500_000, &source, &mut state),
            Some(2.5)
        );
        assert_eq!(
            eval_with_state(&integral, 1_000_000, &source, &mut state),
            Some(10.0)
        );
        assert_eq!(
            eval_with_state(&integral, 0, &source, &mut state),
            Some(0.0),
            "a backwards timestamp resets the accumulator"
        );

        let lowpass = parse("lowpass([A], 0.5)").unwrap();
        let mut state = DerivedState::default();
        assert_eq!(eval_with_state(&lowpass, 0, &source, &mut state), Some(0.0));
        assert_eq!(
            eval_with_state(&lowpass, 500_000, &source, &mut state),
            Some(5.0)
        );
        assert_eq!(
            eval_with_state(&lowpass, 1_000_000, &source, &mut state),
            Some(12.5)
        );
    }

    #[test]
    fn only_one_stateful_function_per_signal() {
        assert!(parse("integral([A])").is_ok());
        assert!(parse("lowpass([A], 1)").is_ok());
        assert!(parse("integral([A]) + lowpass([A], 1)").is_err());
        assert!(parse("integral([A], 1) + lowpass([A], 1)").is_ok());
        assert!(parse("lowpass([A])").is_err());
        assert!(parse("lowpass([A], 0)").is_err());
    }

    #[test]
    fn reference_order_and_validation_are_stable() {
        let expr = parse("[B] + [A] * [B]").unwrap();
        assert_eq!(references(&expr), vec!["B", "A"]);
        assert_eq!(
            parse("1 + 2").unwrap_err(),
            "reference at least one [signal]"
        );
        assert!(parse("abs([A], [B])").is_err());
        assert!(parse("[A").is_err());
        assert!(parse("[A] +").is_err());
        assert_eq!(parse("[A]").unwrap(), Expr::Ref("A".to_string()));
    }

    #[test]
    fn a_definition_round_trips_through_json() {
        let def = DerivedDef {
            id: "d1".into(),
            name: "Error".into(),
            unit: "km/h".into(),
            expression: "[A] - [B]".into(),
            band_set_id: None,
            bands: Vec::new(),
            cuts: vec![10.0],
            names: vec!["ok".into(), "high".into()],
            sources: Vec::new(),
        };
        let text = serde_json::to_string(&def).unwrap();
        let back: DerivedDef = serde_json::from_str(&text).unwrap();
        assert_eq!(back, def);
    }
}
