//! 게시판 '문서' 탭 — 파이썬 판 app/mdview.py(`GET /api/docs` · `/api/docs/view?path=`)의 Rust 판. 파이썬 판 없이(`GN_NO_PYTHON=1`)만 답한다.
//!
//! docs 폴더는 `GN_DOCS`(저장소 docs — 이미지에 넣거나 읽기 전용으로 붙인다). 없으면 목록이 비고 보기는 404.
//! 보이는 것: docs/ 맨 위 · 재난온톨로지 · 아이디어 · 산사태의 `*.md`(docs/api 는 뺀다 — 키 관리 사이트 · 계정 이름).
//! 변환은 파이썬 판이 쓰던 만큼 그대로(머리말 · 제목 · 문단 · 목록 두 단 · 표 · 코드 · 인용/콜아웃 · 굵게 · 기울임 · `코드` ·
//! [링크](http…) · [[위키링크|별칭]]). HTML 은 모두 거른다. 정규식 없이 같은 규칙을 손으로 짰다(뒤를 보는 기울임 규칙 때문에).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

const SHOW: [&str; 4] = ["", "재난온톨로지", "아이디어", "산사태"];

fn callout(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "note" => "참고",
        "info" => "알림",
        "tip" => "도움",
        "important" => "중요",
        "warning" | "caution" => "주의",
        "danger" => "위험",
        "example" => "예",
        "question" => "물음",
        "summary" | "abstract" => "요약",
        "todo" => "할 일",
        _ => return None,
    })
}

/// (docs 안 경로 'a/b.md', 파일)
fn files(docs: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for sub in SHOW {
        let d = if sub.is_empty() {
            docs.to_path_buf()
        } else {
            docs.join(sub)
        };
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut here: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let p = e.path();
                (name.ends_with(".md") && p.is_file()).then(|| {
                    let rel = if sub.is_empty() {
                        name
                    } else {
                        format!("{sub}/{name}")
                    };
                    (rel, p)
                })
            })
            .collect();
        here.sort();
        out.extend(here);
    }
    out
}

fn read(p: &Path) -> String {
    std::fs::read(p)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// 파이썬 `str.splitlines()`
fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let brk = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if brk {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r'
                && let Some(&(j, '\n')) = it.peek()
            {
                it.next();
                end = j + 1;
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// 머리말 `---\n…\n---\n` → (이름: 값, 본문)
fn front(text: &str) -> (Vec<(String, String)>, &str) {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (Vec::new(), text);
    };
    // (.*?)\r?\n---\r?\n — 처음 맞는 곳
    let mut from = 0;
    while let Some(k) = rest[from..].find("\n---") {
        let at = from + k;
        let after = &rest[at + 4..];
        let tail = if after.starts_with('\n') {
            Some(1)
        } else if after.starts_with("\r\n") {
            Some(2)
        } else {
            None
        };
        if let Some(t) = tail {
            let block = rest[..at].strip_suffix('\r').unwrap_or(&rest[..at]);
            let mut meta: Vec<(String, String)> = Vec::new();
            for line in splitlines(block) {
                if !line.starts_with(' ')
                    && let Some((k, v)) = line.split_once(':')
                {
                    let k = k.trim().to_owned();
                    meta.retain(|(n, _)| *n != k);
                    meta.push((k, v.trim().to_owned()));
                }
            }
            return (meta, &after[t..]);
        }
        from = at + 1;
    }
    (Vec::new(), text)
}

fn meta<'a>(m: &'a [(String, String)], k: &str) -> &'a str {
    m.iter()
        .find(|(n, _)| n == k)
        .map_or("", |(_, v)| v.as_str())
}

/// `^#\s+(.+)$`(여러 줄) — 처음 맞는 줄, 없으면 파일 이름
fn title(body: &str, stem: &str) -> String {
    for line in body.split('\n') {
        if let Some(rest) = line.strip_prefix('#')
            && rest.starts_with(char::is_whitespace)
        {
            let t = rest.trim_start().trim_end_matches(['\r']);
            if !t.is_empty() {
                return t.trim().to_owned();
            }
        }
    }
    stem.to_owned()
}

fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".md").unwrap_or(name)
}

/// GET /api/docs — {rows}
pub fn listing(docs: Option<&Path>) -> Value {
    let rows: Vec<Value> = docs
        .map(files)
        .unwrap_or_default()
        .into_iter()
        .map(|(rel, p)| {
            let text = read(&p);
            let (m, body) = front(&text);
            let group = rel.split_once('/').map_or("대시보드", |(g, _)| g);
            json!({"path": rel, "group": group, "title": title(body, stem(&rel)),
                   "summary": meta(&m, "summary"), "updated": meta(&m, "updated")})
        })
        .collect();
    json!({"rows": rows})
}

/// GET /api/docs/view — 목록에 있는 경로만(경로 장난 막기). 없으면 None(404)
pub fn view(docs: Option<&Path>, rel: &str) -> Option<Value> {
    let fs = files(docs?);
    let p = fs.iter().find(|(r, _)| r == rel)?.1.clone();
    let mut names: Vec<(String, String)> = Vec::new();
    for (r, _) in &fs {
        let s = stem(r).to_owned();
        names.retain(|(n, _)| *n != s);
        names.push((s, r.clone()));
    }
    let text = read(&p);
    let (m, body) = front(&text);
    Some(
        json!({"path": rel, "title": title(body, stem(rel)), "summary": meta(&m, "summary"),
                "updated": meta(&m, "updated"), "html": render(body, &names)}),
    )
}

// ── 변환 ────────────────────────────────────────────────────────────

/// 파이썬 `html.escape(s, quote)`
fn esc(s: &str, quote: bool) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' if quote => o.push_str("&quot;"),
            '\'' if quote => o.push_str("&#x27;"),
            c => o.push(c),
        }
    }
    o
}

type Names = [(String, String)];

/// `([^`]+)` → 자리표시 \0N\0
fn take_code(s: &str, code: &mut Vec<String>) -> String {
    let mut o = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('`') {
        o.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('`') {
            Some(0) | None => {
                o.push('`');
                rest = after;
            }
            Some(j) => {
                code.push(after[..j].to_owned());
                o.push_str(&format!("\0{}\0", code.len() - 1));
                rest = &after[j + 1..];
            }
        }
    }
    o.push_str(rest);
    o
}

/// `\[\[([^\]|]+)(?:\|([^\]]+))?\]\]`
fn wiki_links(s: &str, names: &Names) -> String {
    let mut o = String::new();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with("[[")
            && let Some((len, target, alias)) = wiki_at(&s[i + 2..])
        {
            let name = target.split('#').next().unwrap_or("").trim();
            let label = match alias {
                Some(a) => a.to_owned(),
                None => target.replace('#', " › "),
            };
            match names.iter().find(|(n, _)| n == name) {
                Some((_, rel)) => o.push_str(&format!(
                    "<a href=\"#doc={}\" class=\"wl\">{label}</a>",
                    esc(rel, true)
                )),
                None => o.push_str(&format!(
                    "<span class=\"wk\" title=\"위키 문서\">{label}</span>"
                )),
            }
            i += 2 + len;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        o.push(c);
        i += c.len_utf8();
    }
    o
}

/// `[[` 뒤 — (먹은 길이, 대상, 별칭)
fn wiki_at(s: &str) -> Option<(usize, &str, Option<&str>)> {
    let t_end = s.find([']', '|']).unwrap_or(s.len());
    if t_end == 0 || t_end == s.len() {
        return None;
    }
    let target = &s[..t_end];
    let rest = &s[t_end..];
    if let Some(a) = rest.strip_prefix('|') {
        let a_end = a.find(']').unwrap_or(a.len());
        if a_end > 0 && a[a_end..].starts_with("]]") {
            return Some((t_end + 1 + a_end + 2, target, Some(&a[..a_end])));
        }
        return None;
    }
    rest.starts_with("]]").then_some((t_end + 2, target, None))
}

/// `\[([^\]]+)\]\((https?://[^)\s]+)\)`
fn web_links(s: &str) -> String {
    let mut o = String::new();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with('[')
            && let Some((len, text, url)) = link_at(&s[i + 1..])
        {
            o.push_str(&format!(
                "<a href=\"{url}\" target=\"_blank\" rel=\"noopener\">{text}</a>"
            ));
            i += 1 + len;
            continue;
        }
        let c = s[i..].chars().next().unwrap_or(' ');
        o.push(c);
        i += c.len_utf8();
    }
    o
}

fn link_at(s: &str) -> Option<(usize, &str, &str)> {
    let t_end = s.find(']')?;
    if t_end == 0 {
        return None;
    }
    let rest = s[t_end..].strip_prefix("](")?;
    let scheme = if rest.starts_with("https://") {
        8
    } else if rest.starts_with("http://") {
        7
    } else {
        return None;
    };
    let body = &rest[scheme..];
    let u_end = body
        .find(|c: char| c == ')' || c.is_whitespace())
        .unwrap_or(body.len());
    if u_end == 0 || !body[u_end..].starts_with(')') {
        return None;
    }
    let url = &rest[..scheme + u_end];
    Some((t_end + 2 + scheme + u_end + 1, &s[..t_end], url))
}

/// `\*\*(.+?)\*\*` → <b>
fn bold(s: &str) -> String {
    let mut o = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("**") {
        o.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        // 한 글자 이상(줄바꿈 아님) 뒤의 처음 '**'
        let first = after.chars().next();
        let found = match first {
            Some(c) if c != '\n' => {
                let from = c.len_utf8();
                after[from..]
                    .find("**")
                    .map(|k| from + k)
                    .filter(|&k| !after[..k].contains('\n'))
            }
            _ => None,
        };
        match found {
            Some(k) => {
                o.push_str(&format!("<b>{}</b>", &after[..k]));
                rest = &after[k + 2..];
            }
            None => {
                o.push('*');
                rest = &rest[i + 1..];
            }
        }
    }
    o.push_str(rest);
    o
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `(?<![*\w])\*([^*\s][^*]*?)\*(?!\*)` → <i>
fn italic(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut o = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '*'
            && (i == 0 || !(cs[i - 1] == '*' || is_word(cs[i - 1])))
            && let Some(&f) = cs.get(i + 1)
            && f != '*'
            && !f.is_whitespace()
            && let Some(k) = (i + 2..cs.len()).find(|&k| cs[k] == '*')
            && cs.get(k + 1) != Some(&'*')
            && !cs[i + 1..k].contains(&'\n')
        {
            o.push_str("<i>");
            o.extend(&cs[i + 1..k]);
            o.push_str("</i>");
            i = k + 1;
            continue;
        }
        o.push(cs[i]);
        i += 1;
    }
    o
}

fn put_code(s: &str, code: &[String]) -> String {
    let mut o = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('\0') {
        o.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        if digits > 0
            && after[digits..].starts_with('\0')
            && let Some(c) = after[..digits]
                .parse::<usize>()
                .ok()
                .and_then(|n| code.get(n))
        {
            o.push_str(&format!("<code>{c}</code>"));
            rest = &after[digits + 1..];
        } else {
            o.push('\0');
            rest = after;
        }
    }
    o.push_str(rest);
    o
}

fn inline(s: &str, names: &Names) -> String {
    let s = esc(s, false);
    let mut code = Vec::new();
    let s = take_code(&s, &mut code);
    let s = wiki_links(&s, names);
    let s = web_links(&s);
    let s = bold(&s);
    let s = italic(&s);
    put_code(&s, &code)
}

fn table(rows: &[&str], names: &Names) -> String {
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            r.trim()
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_owned())
                .collect()
        })
        .collect();
    let sep = cells.len() > 1
        && cells[1]
            .concat()
            .chars()
            .all(|c| matches!(c, '-' | ':' | ' '));
    let body = if sep { &cells[2..] } else { &cells[1..] };
    let th: String = cells[0]
        .iter()
        .map(|c| format!("<th>{}</th>", inline(c, names)))
        .collect();
    let tb: String = body
        .iter()
        .map(|r| {
            let tds: String = r
                .iter()
                .map(|c| format!("<td>{}</td>", inline(c, names)))
                .collect();
            format!("<tr>{tds}</tr>")
        })
        .collect();
    format!(
        "<div class=\"tw\"><table><thead><tr>{th}</tr></thead><tbody>{tb}</tbody></table></div>"
    )
}

/// `^\s*([-*+]|\d+\.)\s+(.*)$` → (들여쓰기, 표지, 글)
fn list_item(ln: &str) -> Option<(&str, &str, &str)> {
    let body = ln.trim_start();
    let indent = &ln[..ln.len() - body.len()];
    let mlen = if body.starts_with(['-', '*', '+']) {
        1
    } else {
        let d = body.chars().take_while(char::is_ascii_digit).count();
        if d == 0 || !body[d..].starts_with('.') {
            return None;
        }
        d + 1
    };
    let after = &body[mlen..];
    if !after.starts_with(char::is_whitespace) {
        return None;
    }
    Some((indent, &body[..mlen], after.trim_start()))
}

/// 파이썬 `expandtabs(4)` 뒤 길이(공백만 든 글)
fn cols(ws: &str) -> usize {
    ws.chars()
        .fold(0, |c, ch| if ch == '\t' { (c / 4 + 1) * 4 } else { c + 1 })
}

/// `^(#{1,4})\s+(.+)$`(줄 끝 공백을 뗀 줄)
fn heading(st: &str) -> Option<(usize, &str)> {
    let n = st.chars().take_while(|&c| c == '#').count();
    if !(1..=4).contains(&n) {
        return None;
    }
    let rest = &st[n..];
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let t = rest.trim_start();
    (!t.is_empty()).then_some((n, t))
}

fn is_hr(st: &str) -> bool {
    st.len() >= 3 && (st.chars().all(|c| c == '-') || st.chars().all(|c| c == '*'))
}

/// `^\[!(\w+)\][+-]?\s*(.*)$`
fn callout_head(s: &str) -> Option<(&str, &str)> {
    let r = s.strip_prefix("[!")?;
    let end = r.find(|c: char| !is_word(c)).unwrap_or(r.len());
    if end == 0 {
        return None;
    }
    let kind = &r[..end];
    let mut rest = r[end..].strip_prefix(']')?;
    rest = rest
        .strip_prefix('+')
        .or_else(|| rest.strip_prefix('-'))
        .unwrap_or(rest);
    Some((kind, rest.trim_start()))
}

/// 마크다운 → HTML(파이썬 판 mdview.render). names = (문서 이름, 경로)
pub fn render(text: &str, names: &Names) -> String {
    let lines = splitlines(text);
    let mut out: Vec<String> = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<String>| {
        if !para.is_empty() {
            let joined: Vec<&str> = para.iter().map(|x| x.trim()).collect();
            out.push(format!("<p>{}</p>", inline(&joined.join(" "), names)));
            para.clear();
        }
    };
    let mut i = 0;
    while i < lines.len() {
        let ln = lines[i];
        let st = ln.trim();
        if st.starts_with("```") {
            flush(&mut para, &mut out);
            let mut j = i + 1;
            while j < lines.len() && !lines[j].trim().starts_with("```") {
                j += 1;
            }
            let inner = lines[i + 1..j.min(lines.len())].join("\n");
            out.push(format!("<pre><code>{}</code></pre>", esc(&inner, true)));
            i = j + 1;
            continue;
        }
        if st.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        if let Some((n, t)) = heading(st) {
            flush(&mut para, &mut out);
            out.push(format!("<h{0}>{1}</h{0}>", n + 1, inline(t, names)));
            i += 1;
            continue;
        }
        if is_hr(st) {
            flush(&mut para, &mut out);
            out.push("<hr>".into());
            i += 1;
            continue;
        }
        if st.starts_with('|') {
            flush(&mut para, &mut out);
            let mut j = i;
            while j < lines.len() && lines[j].trim().starts_with('|') {
                j += 1;
            }
            out.push(table(&lines[i..j], names));
            i = j;
            continue;
        }
        if st.starts_with('>') {
            flush(&mut para, &mut out);
            let mut j = i;
            while j < lines.len() && lines[j].trim().starts_with('>') {
                j += 1;
            }
            let inner: Vec<&str> = lines[i..j]
                .iter()
                .map(|x| {
                    let r = x.trim_start().strip_prefix('>').unwrap_or(x);
                    match r.chars().next() {
                        Some(c) if c.is_whitespace() => &r[c.len_utf8()..],
                        _ => r,
                    }
                })
                .collect();
            match inner.first().and_then(|f| callout_head(f.trim())) {
                Some((kind, head)) => {
                    let kind_l = kind.to_lowercase();
                    let head = if head.is_empty() {
                        callout(&kind_l).unwrap_or(&kind_l).to_owned()
                    } else {
                        head.to_owned()
                    };
                    out.push(format!(
                        "<div class=\"co {}\"><div class=\"co-h\">{}</div>{}</div>",
                        esc(&kind_l, true),
                        inline(&head, names),
                        render(&inner[1..].join("\n"), names)
                    ));
                }
                None => out.push(format!(
                    "<blockquote>{}</blockquote>",
                    render(&inner.join("\n"), names)
                )),
            }
            i = j;
            continue;
        }
        if list_item(ln).is_some() {
            flush(&mut para, &mut out);
            let mut j = i;
            // (깊음, 번호, 글)
            let mut items: Vec<(bool, bool, String)> = Vec::new();
            while j < lines.len() {
                if let Some((ind, mark, txt)) = list_item(lines[j]) {
                    items.push((
                        cols(ind) >= 2,
                        mark.starts_with(|c: char| c.is_ascii_digit()),
                        txt.to_owned(),
                    ));
                } else if lines[j].starts_with("  ")
                    && !lines[j].trim().is_empty()
                    && !items.is_empty()
                {
                    if let Some(last) = items.last_mut() {
                        last.2.push(' ');
                        last.2.push_str(lines[j].trim());
                    }
                } else {
                    break;
                }
                j += 1;
            }
            let tag = if items[0].1 { "ol" } else { "ul" };
            let mut buf: Vec<String> = vec![format!("<{tag}>")];
            let mut sub: Option<&str> = None;
            for (deep, num, txt) in &items {
                if *deep && buf.last().is_some_and(|b| b.ends_with("</li>")) {
                    if sub.is_none() {
                        let s = if *num { "ol" } else { "ul" };
                        sub = Some(s);
                        if let Some(last) = buf.last_mut() {
                            last.truncate(last.len() - 5);
                            last.push_str(&format!("<{s}>"));
                        }
                    }
                    buf.push(format!("<li>{}</li>", inline(txt, names)));
                    continue;
                }
                if let Some(s) = sub.take() {
                    buf.push(format!("</{s}></li>"));
                }
                buf.push(format!("<li>{}</li>", inline(txt, names)));
            }
            if let Some(s) = sub {
                buf.push(format!("</{s}></li>"));
            }
            buf.push(format!("</{tag}>"));
            out.push(buf.concat());
            i = j;
            continue;
        }
        para.push(ln);
        i += 1;
    }
    flush(&mut para, &mut out);
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n() -> Vec<(String, String)> {
        vec![("목록".into(), "재난온톨로지/목록.md".into())]
    }

    #[test]
    fn inline_rules() {
        let names = n();
        assert_eq!(
            inline("a <b> & `x<y` **굵게** *기울임* 값*2*3", &names),
            "a &lt;b&gt; &amp; <code>x&lt;y</code> <b>굵게</b> <i>기울임</i> 값*2*3"
        );
        assert_eq!(
            inline("[[목록#앞|별칭]] [[없음#절]]", &names),
            "<a href=\"#doc=재난온톨로지/목록.md\" class=\"wl\">별칭</a> <span class=\"wk\" title=\"위키 문서\">없음 › 절</span>"
        );
        assert_eq!(
            inline("[여기](https://a.b/c) [x](ftp://n)", &names),
            "<a href=\"https://a.b/c\" target=\"_blank\" rel=\"noopener\">여기</a> [x](ftp://n)"
        );
        assert_eq!(inline("**a** **", &names), "<b>a</b> **");
    }

    #[test]
    fn blocks() {
        let md = "# 제목\n\n문단 한\n둘\n\n- 하나\n  - 안\n- 둘\n\n1. 가\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\n> [!warning]\n> 조심\n\n```\n<x>\n```\n---\n";
        let h = render(md, &n());
        assert_eq!(
            h,
            "<h2>제목</h2>\n<p>문단 한 둘</p>\n<ul><li>하나<ul><li>안</li></ul></li><li>둘</li></ul>\n<ol><li>가</li></ol>\n\
             <div class=\"tw\"><table><thead><tr><th>a</th><th>b</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table></div>\n\
             <div class=\"co warning\"><div class=\"co-h\">주의</div><p>조심</p></div>\n<pre><code>&lt;x&gt;</code></pre>\n<hr>"
        );
    }

    #[test]
    fn front_and_files() {
        let d = std::env::temp_dir().join(format!("gn-docs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("api")).unwrap();
        std::fs::create_dir_all(d.join("아이디어")).unwrap();
        std::fs::write(
            d.join("01-개요.md"),
            "---\nsummary: 요약\nupdated: 2026-12-06\n---\n# 개요\n[[메모]]\n",
        )
        .unwrap();
        std::fs::write(d.join("아이디어/메모.md"), "본문만\n").unwrap();
        std::fs::write(d.join("api/hrfco.md"), "# 키\n").unwrap();
        let l = listing(Some(&d));
        assert_eq!(
            l["rows"],
            json!([
                {"path": "01-개요.md", "group": "대시보드", "title": "개요", "summary": "요약", "updated": "2026-12-06"},
                {"path": "아이디어/메모.md", "group": "아이디어", "title": "메모", "summary": "", "updated": ""}
            ])
        );
        let v = view(Some(&d), "01-개요.md").unwrap();
        assert_eq!(
            v["html"],
            "<h2>개요</h2>\n<p><a href=\"#doc=아이디어/메모.md\" class=\"wl\">메모</a></p>"
        );
        assert!(view(Some(&d), "api/hrfco.md").is_none());
        assert!(view(Some(&d), "../x.md").is_none());
        assert_eq!(listing(None)["rows"], json!([]));
        let _ = std::fs::remove_dir_all(&d);
    }
}
