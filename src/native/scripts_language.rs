//! `.rxcan` language adapter for canvat's code editor.

use canvat::{
    CodeLanguage, CommentTokens, CompletionContext, CompletionItem, CompletionResult, NewlineEdit,
    OutlineItem, OutlineKind, SignatureContext, SignatureHelp, SimpleLanguage, SyntaxSpan,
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

#[derive(Clone, Debug, Default)]
pub(super) struct RxcanLanguage {
    /// Available CAN message names on the current script node's channel,
    /// paired with a short detail (`message 0x123`).
    messages: Vec<(String, String)>,
}

impl RxcanLanguage {
    pub(super) fn new(messages: Vec<(String, String)>) -> Self {
        Self { messages }
    }
}

/// Whether the caret is positioned where `on message <name>` expects a
/// message name (allowing for a partially typed identifier prefix).
fn in_on_message_name(text: &str, name_start: usize) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let end = name_start.min(chars.len());
    let mut before: String = chars[..end].iter().collect();
    if let Some(index) = before.rfind(['\n', ';', '{', '}']) {
        before = before[index + 1..].to_string();
    }
    if let Some(index) = before.find("//") {
        before.truncate(index);
    }
    let tokens: Vec<&str> = before
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | '='))
        .filter(|token| !token.is_empty())
        .collect();
    tokens.len() >= 2 && tokens[tokens.len() - 2] == "on" && tokens[tokens.len() - 1] == "message"
}

fn is_identifier_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn message_insert_text(name: &str) -> String {
    if is_identifier_name(name) {
        name.to_string()
    } else {
        format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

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

fn lower_chars(text: &str) -> Vec<char> {
    text.chars()
        .map(|ch| ch.to_lowercase().next().unwrap_or(ch))
        .collect()
}

fn boundary_at(chars: &[char], index: usize) -> bool {
    if index == 0 || chars[index] == '_' {
        return true;
    }
    index > 0 && chars[index - 1].is_lowercase() && chars[index].is_uppercase()
}

/// Score a candidate against the typed prefix using smart fuzzy rules: exact /
/// prefix matches rank first, then contiguous substrings, then ordered
/// subsequence matches (CamelCase / word-boundary hits rank higher and smaller
/// gaps rank better). Lower score is better; `None` means no match.
fn fuzzy_score(candidate: &str, needle: &str) -> Option<i32> {
    if needle.is_empty() {
        return Some(0);
    }
    let cand_chars: Vec<char> = candidate.chars().collect();
    let cand_lower = lower_chars(candidate);
    let needle_lower = lower_chars(needle);
    if needle_lower.is_empty() {
        return Some(0);
    }
    if cand_lower.len() < needle_lower.len() {
        return None;
    }
    if cand_lower[..needle_lower.len()] == needle_lower[..] {
        return Some((cand_lower.len() - needle_lower.len()) as i32);
    }
    if let Some(pos) = cand_lower
        .windows(needle_lower.len())
        .position(|window| window == needle_lower.as_slice())
    {
        let boundary = boundary_at(&cand_chars, pos);
        let score = 100 + pos as i32 * 4 + (cand_lower.len() - needle_lower.len()) as i32 * 2
            - if boundary { 25 } else { 0 };
        return Some(score);
    }
    let mut matched = 0usize;
    let mut first = None;
    let mut previous = None;
    let mut gaps = 0i32;
    let mut boundary_bonus = 0i32;
    for (index, &ch) in cand_lower.iter().enumerate() {
        if matched >= needle_lower.len() {
            break;
        }
        if ch != needle_lower[matched] {
            continue;
        }
        if let Some(prev) = previous {
            gaps += index.saturating_sub(prev + 1) as i32;
        } else {
            first = Some(index);
        }
        if boundary_at(&cand_chars, index) {
            boundary_bonus += 1;
        }
        previous = Some(index);
        matched += 1;
    }
    if matched < needle_lower.len() {
        return None;
    }
    let first = first.unwrap_or(0) as i32;
    let length_penalty = (cand_lower.len() - needle_lower.len()) as i32 * 2;
    Some(300 + first * 4 + gaps * 3 + length_penalty - boundary_bonus * 8)
}

fn sorted_items(mut ranked: Vec<(i32, u8, CompletionItem)>) -> Vec<CompletionItem> {
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.label.cmp(&b.2.label))
    });
    ranked.into_iter().map(|(_, _, item)| item).collect()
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

    fn newline_edit(&self, text: &str, caret: usize, tab_width: u16) -> Option<NewlineEdit> {
        let chars: Vec<char> = text.chars().collect();
        let caret = caret.min(chars.len());
        let prev = caret
            .checked_sub(1)
            .and_then(|index| chars.get(index))
            .copied()?;
        let next = chars.get(caret).copied()?;
        if prev != '{' || next != '}' {
            return None;
        }
        let line_start = chars[..caret]
            .iter()
            .rposition(|&ch| ch == '\n')
            .map_or(0, |index| index + 1);
        let tab = tab_width.max(1) as usize;
        let mut base = 0usize;
        for &ch in &chars[line_start..] {
            match ch {
                ' ' => base += 1,
                '\t' => base = (base / tab + 1) * tab,
                _ => break,
            }
        }
        let child = base + tab;
        let insert = format!("\n{}\n{}", " ".repeat(child), " ".repeat(base));
        let caret_offset = 1 + child;
        Some(NewlineEdit::insert(caret, insert, caret_offset))
    }

    fn completions(&self, ctx: &CompletionContext<'_>) -> Option<CompletionResult> {
        let (start, prefix) = match identifier_before(ctx.text, ctx.caret) {
            Some((start, prefix)) => (start, prefix),
            None => (ctx.caret, String::new()),
        };
        let needle = prefix.to_lowercase();
        if in_on_message_name(ctx.text, start) {
            let mut ranked = Vec::new();
            for (name, detail) in &self.messages {
                let Some(score) = fuzzy_score(name, &needle) else {
                    continue;
                };
                ranked.push((
                    score,
                    0,
                    CompletionItem::new(name.clone(), message_insert_text(name))
                        .detail(detail.clone())
                        .rank(0),
                ));
            }
            if ranked.is_empty() {
                return None;
            }
            return Some(CompletionResult::new(
                start,
                ctx.caret,
                sorted_items(ranked),
            ));
        }
        if prefix.is_empty() && !ctx.explicit {
            return None;
        }
        let mut ranked = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (name, usage) in crate::script::SCRIPT_HELP {
            if !seen.insert((*name).to_string()) {
                continue;
            }
            let Some(score) = fuzzy_score(name, &needle) else {
                continue;
            };
            let mut item = CompletionItem::new(*name, format!("{name}()"))
                .detail(*usage)
                .rank(0);
            item = item.caret(name.chars().count() + 1);
            ranked.push((score, 0, item));
        }
        for (name, detail) in local_names(ctx.text) {
            if !seen.insert(name.clone()) {
                continue;
            }
            let Some(score) = fuzzy_score(&name, &needle) else {
                continue;
            };
            ranked.push((
                score,
                1,
                CompletionItem::new(name.clone(), name)
                    .detail(detail)
                    .rank(1),
            ));
        }
        for keyword in KEYWORDS {
            if !seen.insert((*keyword).to_string()) {
                continue;
            }
            let Some(score) = fuzzy_score(keyword, &needle) else {
                continue;
            };
            ranked.push((
                score,
                2,
                CompletionItem::new(*keyword, *keyword)
                    .detail("keyword")
                    .rank(2),
            ));
        }
        if ranked.is_empty() {
            return None;
        }
        Some(CompletionResult::new(
            start,
            ctx.caret,
            sorted_items(ranked),
        ))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(language: &RxcanLanguage, text: &str, explicit: bool) -> Option<CompletionResult> {
        language.completions(&CompletionContext {
            text,
            caret: text.chars().count(),
            explicit,
        })
    }

    #[test]
    fn on_message_context_completes_available_message_names() {
        let language = RxcanLanguage::new(vec![
            ("EngineStatus".into(), "message 0x100".into()),
            ("Engine Cmd".into(), "message 0x200".into()),
            ("BrakeInfo".into(), "message 0x300".into()),
        ]);
        let all = complete(&language, "on message ", false).expect("message list after space");
        let labels: Vec<&str> = all.items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, ["BrakeInfo", "Engine Cmd", "EngineStatus"]);

        let filtered = complete(&language, "on message Eng", false).expect("filtered messages");
        let labels: Vec<&str> = filtered
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(labels, ["Engine Cmd", "EngineStatus"]);
        assert_eq!(
            filtered.items[0].insert, "\"Engine Cmd\"",
            "names with spaces insert a quoted string literal"
        );
        assert_eq!(filtered.items[1].insert, "EngineStatus");
        assert_eq!(filtered.start, "on message ".chars().count());

        assert!(complete(&language, "on message Br", false).is_some());
        assert!(
            complete(&language, "on message Br", false)
                .unwrap()
                .items
                .iter()
                .all(|item| item.label == "BrakeInfo")
        );
        assert!(
            complete(&language, "let x = ", false).is_none(),
            "ordinary empty positions still wait for typing or explicit completion"
        );
    }

    #[test]
    fn enter_between_braces_expands_rxcan_block_and_indents_cursor() {
        let language = RxcanLanguage::default();
        let source = "on message BrakeInfo {}";
        let closing = source
            .chars()
            .position(|ch| ch == '}')
            .expect("closing brace");
        let edit = language
            .newline_edit(source, closing, 4)
            .expect("brace-pair newline edit");
        assert_eq!(edit.start, closing);
        assert_eq!(edit.end, closing);
        assert_eq!(edit.insert, "\n    \n");
        assert_eq!(edit.caret, 5);

        let mut editor = canvat::CodeEditorState::with_text(source);
        editor.set_cursor_index(closing);
        editor.handle_key(
            canvat::KeyEvent {
                key: canvat::Key::Enter,
                ctrl: false,
                alt: false,
                shift: false,
            },
            0,
            &language,
        );
        assert_eq!(editor.text(), "on message BrakeInfo {\n    \n}");
        assert_eq!(editor.cursor(), canvat::LineCol::new(2, 5));

        let nested = "    on message BrakeInfo {}";
        let close = nested.chars().position(|ch| ch == '}').unwrap();
        let edit = language.newline_edit(nested, close, 4).unwrap();
        assert_eq!(edit.insert, "\n        \n    ");

        assert!(
            language
                .newline_edit("on message BrakeInfo {}", 3, 4)
                .is_none(),
            "Enter away from a brace pair keeps default behavior"
        );
    }

    #[test]
    fn completions_use_fuzzy_subsequence_ranking() {
        assert!(fuzzy_score("fread", "fre").is_some());
        assert!(fuzzy_score("ferror", "fer").is_some());
        assert!(fuzzy_score("frame", "fre").is_some());
        assert!(fuzzy_score("_Field_range_", "fre").is_some());
        assert!(fuzzy_score("EngineStatus", "engs").is_some());
        assert!(fuzzy_score("EngineStatus", "xyz").is_none());

        let language = RxcanLanguage::new(vec![
            ("fread_s".into(), "0".into()),
            ("frame".into(), "1".into()),
            ("fread".into(), "2".into()),
            ("ferror".into(), "3".into()),
            ("xyz".into(), "4".into()),
        ]);
        let result = complete(&language, "on message fre", false).expect("fuzzy messages");
        let labels: Vec<&str> = result
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect();
        assert_eq!(labels[0], "fread", "prefix matches rank first: {labels:?}");
        assert!(labels.contains(&"fread_s"));
        assert!(labels.contains(&"frame"));
        assert!(
            !labels.contains(&"ferror"),
            "order-sensitive subsequence: {labels:?}"
        );
        assert!(!labels.contains(&"xyz"));

        let scripts = complete(&RxcanLanguage::default(), "frs", false).expect("fuzzy builtin");
        let labels: Vec<&str> = scripts
            .items
            .iter()
            .map(|item| item.label.as_str())
            .collect();
        assert!(labels.contains(&"fr_send"), "{labels:?}");
    }
}
