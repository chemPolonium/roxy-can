//! `.rxcan` language adapter for canvat's code editor.

use canvat::{
    CodeLanguage, CommentTokens, CompletionContext, CompletionItem, CompletionResult, OutlineItem,
    OutlineKind, SignatureContext, SignatureHelp, SimpleLanguage, SyntaxSpan,
};

const KEYWORDS: &[&str] = &[
    "on",
    "start",
    "stop",
    "timer",
    "message",
    "extended",
    "fr",
    "slot",
    "errorFrame",
    "if",
    "else",
    "for",
    "while",
    "return",
    "let",
    "var",
    "const",
    "true",
    "false",
    "break",
    "continue",
    "this",
    "node",
    "fn",
];

pub(super) struct RxcanLanguage;

fn simple() -> SimpleLanguage {
    SimpleLanguage::new(KEYWORDS.iter().copied()).with_name("rxcan")
}

fn identifier_before(text: &str, caret: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let is_start = |c: char| c.is_alphabetic() || c == '_';
    let is_part = |c: char| c.is_alphanumeric() || c == '_';
    let mut start = caret;
    while start > 0 && is_part(chars[start - 1]) {
        start -= 1;
    }
    if start == caret {
        return None;
    }
    if !is_start(chars[start]) {
        return None;
    }
    Some((start, chars[start..caret].iter().collect()))
}

fn local_names(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if chars[i].is_alphabetic() || chars[i] == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if (word == "let" || word == "var" || word == "const" || word == "fn")
                && let Some((_, name_start)) = next_identifier(&chars, i)
            {
                let (_, name) = identifier_from(&chars, name_start);
                if !name.is_empty() && seen.insert(name.clone()) {
                    let detail = match word.as_str() {
                        "fn" => format!("fn {name}(…)"),
                        "let" => format!("let {name}"),
                        _ => word.clone(),
                    };
                    out.push((name, detail));
                }
            }
            continue;
        }
        i += 1;
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn next_identifier(chars: &[char], from: usize) -> Option<(usize, usize)> {
    let mut i = from;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() || !(chars[i].is_alphabetic() || chars[i] == '_') {
        return None;
    }
    Some((i, i))
}

fn identifier_from(chars: &[char], start: usize) -> (usize, String) {
    let mut end = start;
    while end < chars.len() && (chars[end].is_alphanumeric() || chars[end] == '_') {
        end += 1;
    }
    (end, chars[start..end].iter().collect())
}

fn usage_args(usage: &str) -> Vec<String> {
    let Some(open) = usage.find('(') else {
        return Vec::new();
    };
    let Some(close) = usage.rfind(')') else {
        return Vec::new();
    };
    if close <= open + 1 {
        return Vec::new();
    }
    usage[open + 1..close]
        .split(',')
        .map(|arg| arg.trim().to_string())
        .filter(|arg| !arg.is_empty())
        .collect()
}

fn call_at_caret(text: &str, caret: usize) -> Option<(String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut i = caret;
    let mut quote: Option<char> = None;
    let mut open = None;
    while i > 0 {
        i -= 1;
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == q && (i == 0 || chars[i - 1] != '\\') {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            ')' => depth += 1,
            '(' => {
                if depth == 0 {
                    open = Some(i);
                    break;
                }
                depth -= 1;
            }
            ',' if depth == 0 => commas += 1,
            '\n' if depth == 0 => break,
            _ => {}
        }
    }
    let open = open?;
    let mut start = open;
    while start > 0 && chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let ident_end = start;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    let name: String = chars[start..ident_end].iter().collect();
    if name.is_empty() {
        return None;
    }
    Some((name, commas))
}

impl CodeLanguage for RxcanLanguage {
    fn name(&self) -> &str {
        "rxcan"
    }

    fn highlight(&self, text: &str) -> Vec<Vec<SyntaxSpan>> {
        simple().highlight(text)
    }

    fn comment_tokens(&self) -> CommentTokens<'_> {
        CommentTokens {
            line: "//",
            block: Some(("/*", "*/")),
        }
    }

    fn completions(&self, ctx: &CompletionContext<'_>) -> Option<CompletionResult> {
        let (start, prefix) = match identifier_before(ctx.text, ctx.caret) {
            Some((start, prefix)) => (start, prefix),
            None if ctx.explicit => (ctx.caret, String::new()),
            None => return None,
        };
        let needle = prefix.to_lowercase();
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (name, usage) in crate::script::SCRIPT_HELP {
            if !seen.insert((*name).to_string()) {
                continue;
            }
            if !needle.is_empty() && !name.to_lowercase().starts_with(&needle) {
                continue;
            }
            let mut item = CompletionItem::new(*name, format!("{name}()"))
                .detail(*usage)
                .rank(0);
            item = item.caret(name.chars().count() + 1);
            items.push(item);
        }
        for (name, detail) in local_names(ctx.text) {
            if !seen.insert(name.clone()) {
                continue;
            }
            if !needle.is_empty() && !name.to_lowercase().starts_with(&needle) {
                continue;
            }
            items.push(
                CompletionItem::new(name.clone(), name)
                    .detail(detail)
                    .rank(1),
            );
        }
        for keyword in KEYWORDS {
            if !seen.insert((*keyword).to_string()) {
                continue;
            }
            if !needle.is_empty() && !keyword.to_lowercase().starts_with(&needle) {
                continue;
            }
            items.push(
                CompletionItem::new(*keyword, *keyword)
                    .detail("keyword")
                    .rank(2),
            );
        }
        if items.is_empty() {
            return None;
        }
        items.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.label.cmp(&b.label)));
        Some(CompletionResult::new(start, ctx.caret, items))
    }

    fn signature(&self, ctx: &SignatureContext<'_>) -> Option<SignatureHelp> {
        let (name, active) = call_at_caret(ctx.text, ctx.caret)?;
        if let Some((_, usage)) = crate::script::SCRIPT_HELP
            .iter()
            .find(|(candidate, _)| *candidate == name.as_str())
        {
            let args = usage_args(usage);
            if args.is_empty() {
                return None;
            }
            let active = active.min(args.len().saturating_sub(1));
            return Some(SignatureHelp::new(name, args, active));
        }
        // Local top-level function declarations: `fn name(a, b) {`.
        for line in ctx.text.lines() {
            let trimmed = line.trim_start();
            let Some(rest) = trimmed.strip_prefix("fn ") else {
                continue;
            };
            let Some(open) = rest.find('(') else {
                continue;
            };
            let declared = rest[..open].trim();
            if declared != name {
                continue;
            }
            let Some(close) = rest[open + 1..].find(')') else {
                continue;
            };
            let args: Vec<String> = rest[open + 1..open + 1 + close]
                .split(',')
                .map(|arg| arg.trim().to_string())
                .filter(|arg| !arg.is_empty())
                .collect();
            if args.is_empty() {
                return None;
            }
            let active = active.min(args.len().saturating_sub(1));
            return Some(SignatureHelp::new(name, args, active));
        }
        None
    }

    fn outline(&self, text: &str) -> Vec<OutlineItem> {
        let mut out = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") || trimmed.is_empty() {
                continue;
            }
            let label = trimmed
                .split('{')
                .next()
                .unwrap_or(trimmed)
                .trim()
                .to_string();
            if label.starts_with("on ") {
                out.push(OutlineItem::new(
                    label,
                    OutlineKind::Handler,
                    index as u32 + 1,
                    1,
                ));
            } else if label.starts_with("fn ") {
                let name = label
                    .strip_prefix("fn ")
                    .unwrap_or(&label)
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                out.push(OutlineItem::new(
                    if name.is_empty() { label } else { name },
                    OutlineKind::Function,
                    index as u32 + 1,
                    1,
                ));
            }
        }
        out
    }
}
