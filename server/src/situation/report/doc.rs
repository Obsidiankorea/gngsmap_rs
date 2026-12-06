//! 위키 글 — 파이썬 판 aireport 의 `_index` · `page` · `ref` · `_rows` · `_block` · `_table` · `_history` · `_uosim` · `_cases` ·
//! `_pan` · `_pan_scenes` · `_record_items` · `_checks`.
//!
//! 파이썬 판은 위키 목록(`_index`)과 머리말(`page`) · 사례(`_cases`) · 판례 장면(`_pan_scenes`) · 블록(`_block`)을 **비울 때까지** 기억한다.
//! 그래서 위키 목록에 드는 모든 폴더 · `.md` 의 ctime 이 Rust 가 넘긴 비우기보다 앞일 때만 읽는다(`Doc::load`) — 그 뒤 채운 파이썬 판 기억은 지금 글과 같다.
//! 목록 차례는 파이썬 3.13 `Path.rglob("*.md")`(scandir 차례 · 뽑은 폴더의 아이 폴더 파일을 먼저, 쌓기는 나중 것부터) 그대로 —
//! 차례가 글에 나오는 곳(사례 · 같은 번호로 시작하는 판례)이 있어서다. 같은 이름(stem)이 둘이면 넘긴다.

use std::path::{Path, PathBuf};

use crate::{
    pyjson::strip,
    wiki::{Wiki, fm_get, read_text, rules::ctime},
};

const SKIP: [&str; 3] = [".obsidian", "_install", "raw"];

pub(in crate::situation) struct Doc {
    root: PathBuf,
    /// (stem, 상대 경로 조각) — `_index` 의 dict 차례
    idx: Vec<(String, Vec<String>)>,
}

/// 폴더 하나 — (`.md` 이름들, 아이 폴더들) scandir 차례. 애매한 모양이면 None.
fn scan(dir: &Path) -> Option<(Vec<String>, Vec<String>)> {
    let (mut md, mut dirs) = (Vec::new(), Vec::new());
    for ent in std::fs::read_dir(dir).ok()? {
        let ent = ent.ok()?;
        let name = ent.file_name().into_string().ok()?;
        let ft = ent.file_type().ok()?;
        let is_md = name.ends_with(".md");
        if ft.is_dir() {
            if is_md {
                return None; // `.md` 폴더 — rglob 이 내놓는다
            }
            dirs.push(name);
        } else if ft.is_file() {
            if is_md {
                if name.starts_with('.') {
                    return None;
                }
                md.push(name);
            }
        } else {
            return None; // 바로가기 · 특수 파일
        }
    }
    Some((md, dirs))
}

/// 파이썬 3.13 `Path.rglob("*.md")` 차례 — 뿌리의 `.md`, 그다음 폴더를 쌓기에서 꺼낼 때마다(나중에 넣은 것부터) 그 아이 폴더들의
/// `.md` 를 scandir 차례로 내놓고 아이 폴더를 쌓는다. `check` 는 지나는 폴더 · 글마다(경로, 상대 조각) — None 이면 멈춤.
fn rglob(
    root: &Path,
    mut check: impl FnMut(&Path, &[String]) -> Option<()>,
) -> Option<Vec<Vec<String>>> {
    let mut files: Vec<Vec<String>> = Vec::new();
    check(root, &[])?;
    let (md0, dirs0) = scan(root)?;
    for m in md0 {
        let rel = vec![m];
        check(&root.join(&rel[0]), &rel)?;
        files.push(rel);
    }
    // 쌓기 — (상대 조각, 아이 폴더 이름들)
    let mut stack: Vec<(Vec<String>, Vec<String>)> = vec![(Vec::new(), dirs0)];
    while let Some((rel, subs)) = stack.pop() {
        for c in subs {
            let mut crel = rel.clone();
            crel.push(c);
            let p = crel.iter().fold(root.to_path_buf(), |p, x| p.join(x));
            check(&p, &crel)?;
            let (md, dirs) = scan(&p)?;
            for m in md {
                let mut frel = crel.clone();
                frel.push(m);
                check(&p.join(frel.last()?), &frel)?;
                files.push(frel);
            }
            stack.push((crel, dirs));
        }
    }
    Some(files)
}

/// aireport._index — (stem, 상대 조각), `.obsidian` · `_install` · `raw` 가 든 경로는 뺀다. 같은 stem 이 둘이면 None.
fn index(files: Vec<Vec<String>>) -> Option<Vec<(String, Vec<String>)>> {
    let mut idx: Vec<(String, Vec<String>)> = Vec::new();
    for rel in files {
        if rel.iter().any(|x| SKIP.contains(&x.as_str())) {
            continue;
        }
        let stem = rel.last()?.strip_suffix(".md")?.to_owned();
        if idx.iter().any(|(s, _)| *s == stem) {
            return None; // 같은 이름 — 파이썬 판은 앞의 것(판마다 차례가 다를 수 있다)
        }
        idx.push((stem, rel));
    }
    Some(idx)
}

impl Doc {
    /// 위키 목록이 파이썬 판 기억과 같다고 증명할 수 있을 때만
    pub(in crate::situation) fn load(w: &Wiki) -> Option<Doc> {
        let root = w.root().to_path_buf();
        if !std::fs::metadata(&root).ok()?.is_dir() {
            return None;
        }
        let root_skip = root
            .components()
            .any(|c| c.as_os_str().to_str().is_some_and(|s| SKIP.contains(&s)));
        let mut settled = true;
        let files = rglob(&root, |p, rel| {
            if root_skip || rel.iter().any(|x| SKIP.contains(&x.as_str())) {
                return Some(()); // _index 가 보지 않는 곳
            }
            let t = ctime(&std::fs::metadata(p).ok()?).ok()?;
            settled &= w.before_reset(t);
            Some(())
        })?;
        if !settled {
            return None;
        }
        let idx = if root_skip { Vec::new() } else { index(files)? };
        Some(Doc { root, idx })
    }

    pub(in crate::situation) fn names(&self) -> impl Iterator<Item = &str> {
        self.idx.iter().map(|(s, _)| s.as_str())
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        let (_, rel) = self.idx.iter().find(|(s, _)| s == name)?;
        Some(rel.iter().fold(self.root.clone(), |p, x| p.join(x)))
    }

    /// `_index().get(name).read_text("utf-8")` — Some(None) 은 목록에 없음, None 은 못 읽음(파이썬 판 500 — 넘김)
    pub(in crate::situation) fn text(&self, name: &str) -> Option<Option<String>> {
        match self.path(name) {
            None => Some(None),
            Some(p) => read_text(&p).map(Some),
        }
    }

    /// aireport.page(name) — (summary, src, date). 목록에 없으면 빈 글 셋.
    pub(in crate::situation) fn page(&self, name: &str) -> Option<(String, String, String)> {
        let Some(t) = self.text(name)? else {
            return Some(Default::default());
        };
        let fm = front(&t);
        Some((
            fm_get(fm, "summary"),
            fm_get(fm, "출처"),
            fm_get(fm, "기준일"),
        ))
    }

    /// aireport.ref(name)
    pub(in crate::situation) fn ref_(&self, name: &str) -> Option<String> {
        let (_, src, date) = self.page(name)?;
        let mut s = format!("[[{name}]]");
        if !src.is_empty() {
            s += &format!(" — {src}");
        }
        if !date.is_empty() {
            s += &format!(" (기준일 {date})");
        }
        Some(s)
    }

    /// aireport._rows(name) — 표 줄의 (첫 칸, 둘째 칸)
    pub(in crate::situation) fn rows(&self, name: &str) -> Option<Vec<(String, String)>> {
        let Some(t) = self.text(name)? else {
            return Some(Vec::new());
        };
        let mut out = Vec::new();
        for ln in splitlines(&t) {
            let c = cells(ln, false);
            if ln.starts_with('|') && c.len() >= 2 && !dashes(&c[0]) {
                out.push((c[0].clone(), c[1].clone()));
            }
        }
        Some(out)
    }

    /// aireport._block(name, bid) 이 문단을 찾는가 — `[[문서#^ID]]`
    pub(in crate::situation) fn block_found(&self, link: &str) -> Option<bool> {
        let (name, bid) = link.split_once("#^").unwrap_or((link, ""));
        let Some(t) = self.text(name)? else {
            return Some(false);
        };
        let tail = format!(" ^{bid}");
        Some(
            splitlines(&t)
                .iter()
                .any(|ln| ln.trim_end_matches(py_space).ends_with(&tail)),
        )
    }

    /// aireport._table(page, heading) — '## 제목' 아래 표 줄(머리줄 · 구분선 뺀 것)
    pub(in crate::situation) fn table(
        &self,
        page: &str,
        heading: &str,
    ) -> Option<Vec<Vec<String>>> {
        let Some(t) = self.text(page)? else {
            return Some(Vec::new());
        };
        let Some((_, after)) = t.split_once(&format!("## {heading}")) else {
            return Some(Vec::new());
        };
        let sec = after.split_once("\n## ").map_or(after, |(a, _)| a);
        let mut out = Vec::new();
        for ln in splitlines(sec) {
            let c = cells(ln, true);
            if ln.starts_with('|')
                && c.len() >= 2
                && !dashes(&c[0])
                && !["단계", "반", "기관"].contains(&c[0].as_str())
            {
                out.push(c);
            }
        }
        Some(out)
    }

    /// aireport._history(siguns, n) — [[경남 자연재난 이력]] 표에서 그 시군이 든 사건
    pub(in crate::situation) fn history(&self, siguns: &[String], n: usize) -> Option<Vec<String>> {
        let Some(t) = self.text("경남 자연재난 이력")? else {
            return Some(vec!["위키에 [[경남 자연재난 이력]] 이 없다".into()]);
        };
        let mut rows = Vec::new();
        for ln in splitlines(&t) {
            let c = cells(ln, false);
            if !ln.starts_with('|') || c.len() < 8 {
                continue;
            }
            // c[0][:4].isdigit() — 유니코드 숫자 글자는 넘긴다
            let head: Vec<char> = c[0].chars().take(4).collect();
            if head.iter().any(|ch| !ch.is_ascii() && ch.is_numeric()) {
                return None;
            }
            if head.is_empty() || !head.iter().all(char::is_ascii_digit) {
                continue;
            }
            let area = &c[7];
            if siguns.iter().any(|sg| area.contains(sg.as_str()))
                || area.contains("전 시군")
                || area.contains("개 시군")
            {
                let blank = |x: &str| ["–", "-", ""].contains(&x);
                let dead: Vec<String> = [
                    (!blank(&c[3])).then(|| format!("사망 {}", c[3])),
                    (!blank(&c[4])).then(|| format!("실종 {}", c[4])),
                ]
                .into_iter()
                .flatten()
                .collect();
                let dead = dead.join("·");
                rows.push(
                    format!(
                        "{} {} {} — {}이재민 {} · 재산피해 {}억 · {area}",
                        c[0],
                        c[1],
                        c[2],
                        if dead.is_empty() {
                            String::new()
                        } else {
                            format!("{dead} · ")
                        },
                        c[5],
                        c[6]
                    )
                    .replace("**", ""),
                );
            }
        }
        rows.truncate(n);
        if rows.is_empty() {
            rows.push("이 시군이 든 사건이 위키 표에 없다".into());
        }
        Some(rows)
    }

    /// aireport._uosim(siguns) — [[경남 시군별 우심피해 이력]]
    pub(in crate::situation) fn uosim(&self, siguns: &[String]) -> Option<Vec<String>> {
        let Some(t) = self.text("경남 시군별 우심피해 이력")? else {
            return Some(Vec::new());
        };
        let mut head: Option<Vec<String>> = None;
        let mut out: Vec<(String, (Vec<String>, String))> = Vec::new();
        for ln in splitlines(&t) {
            let c = cells(ln, false);
            if !ln.starts_with('|') || c.len() < 4 {
                continue;
            }
            if c[0] == "시군" {
                head = Some(c);
                continue;
            }
            let Some(h) = &head else { continue };
            if dashes(&c[0]) {
                continue;
            }
            let bare: String = c[0].chars().filter(|ch| *ch != '[' && *ch != ']').collect();
            let name = bare.replace(['시', '군'], "");
            let short = crate::meeting::SIGUN_FULL
                .iter()
                .find(|(_, f)| *f == bare)
                .map_or(name, |(k, _)| (*k).to_owned());
            let mut yrs = Vec::new();
            for i in 1..h.len().saturating_sub(2) {
                if i < c.len() && !["–", "-", ""].contains(&c[i].as_str()) {
                    yrs.push(format!("{} {}", h[i], drop_paren_num(&c[i])?));
                }
            }
            let last2 = c[c.len() - 2].clone();
            match out.iter_mut().find(|(k, _)| *k == short) {
                Some(slot) => slot.1 = (yrs, last2),
                None => out.push((short, (yrs, last2))),
            }
        }
        let (mut rows, mut none) = (Vec::new(), Vec::new());
        for sg in siguns {
            if let Some((_, (yrs, n))) = out.iter().find(|(k, _)| k == sg) {
                if yrs.is_empty() {
                    none.push(sg.clone());
                } else {
                    rows.push(format!("{sg} — 우심피해 {n}회: {}", yrs.join(" · ")));
                }
            }
        }
        if !none.is_empty() {
            rows.push(format!("{} — 2014~2024 우심피해 없음", none.join(" · ")));
        }
        Some(rows)
    }

    /// aireport._cases() — 이력/ 의 사례 페이지 '## 기상' 표: (이름, [(시군, total, day, h1)], summary)
    #[allow(clippy::type_complexity)]
    pub(in crate::situation) fn cases(
        &self,
    ) -> Option<Vec<(String, Vec<(String, f64, f64, f64)>)>> {
        let mut out = Vec::new();
        for (name, rel) in &self.idx {
            // "이력" in p_.parts — 뿌리 경로 조각도 든다
            let in_root = self
                .root
                .components()
                .any(|c| c.as_os_str().to_str() == Some("이력"));
            if !in_root && !rel.iter().any(|x| x == "이력") {
                continue;
            }
            let t = self.text(name)??;
            if !front(&t).contains("사례") {
                continue;
            }
            let sec = match t.split_once("## 기상") {
                Some((_, a)) => a.split_once("\n## ").map_or(a, |(x, _)| x),
                None => "",
            };
            let mut rows: Vec<(String, f64, f64, f64)> = Vec::new();
            for ln in splitlines(sec) {
                let c = cells(ln, false);
                if !(ln.starts_with('|')
                    && c.len() >= 4
                    && crate::meeting::SIGUN_FULL.iter().any(|(k, _)| *k == c[0]))
                {
                    continue;
                }
                let nums: Vec<Option<&str>> =
                    c[1..4].iter().map(|x| mm_num(x)).collect::<Option<_>>()?;
                if nums.iter().all(Option::is_some) {
                    let f = |s: Option<&str>| -> Option<f64> { py_float(s?) };
                    let v = (f(nums[0])?, f(nums[1])?, f(nums[2])?);
                    match rows.iter_mut().find(|r| r.0 == c[0]) {
                        Some(r) => (r.1, r.2, r.3) = v,
                        None => rows.push((c[0].clone(), v.0, v.1, v.2)),
                    }
                }
            }
            if !rows.is_empty() {
                // page(name) 도 부른다(summary — 보고에는 쓰지 않지만 머리말을 읽는다)
                self.page(name)?;
                out.push((name.clone(), rows));
            }
        }
        Some(out)
    }

    /// aireport._pan_scenes() — {장면: [번호…]}(이름 차례로 훑음)
    pub(in crate::situation) fn pan_scenes(&self) -> Option<Vec<(String, Vec<i64>)>> {
        let mut items: Vec<&(String, Vec<String>)> = self.idx.iter().collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        let mut out: Vec<(String, Vec<i64>)> = Vec::new();
        for (stem, _) in items {
            let Some(num) = pan_num(stem)? else { continue };
            let t = self.text(stem)??;
            let Some(a) = applies(front(&t)) else {
                continue;
            };
            for sc in a.split(',') {
                let sc = strip(sc).trim_matches('"');
                if sc.is_empty() {
                    continue;
                }
                match out.iter_mut().find(|(k, _)| k == sc) {
                    Some((_, v)) => v.push(num),
                    None => out.push((sc.to_owned(), vec![num])),
                }
            }
        }
        Some(out)
    }

    /// aireport._pan(num, scene) — 판례 문서 하나. Some(None) 은 없음.
    pub(in crate::situation) fn pan(&self, num: i64, scene: &str) -> Option<Option<Pan>> {
        let pre = format!("판례 {num:02} ");
        let Some(stem) = self.names().find(|k| k.starts_with(&pre)) else {
            return Some(None);
        };
        let stem = stem.to_owned();
        let t = self.text(&stem)??;
        let fm = front(&t);
        let g = |k: &str| fm_get(fm, k).trim_matches('"').to_owned();
        let mut app = String::new();
        if let Some((_, a)) = t.split_once("## 도·시군 등 업무 적용") {
            let (_, b) = a.split_once('\n')?; // [1] — 없으면 IndexError
            let b = strip(b);
            app = b
                .split_once("\n\n")
                .map_or(b, |(x, _)| x)
                .replace('\n', " ");
        }
        let summ = g("summary");
        let summ = summ
            .split_once(" — ")
            .map_or(summ.as_str(), |(_, b)| b)
            .to_owned();
        Some(Some(Pan {
            court: g("court"),
            date: g("decision_date"),
            no: g("case_number"),
            kind: g("legal_type"),
            status: g("status"),
            grade: g("evidence_grade"),
            summary: summ,
            apply: app,
            check: checks(&t, scene),
            stem,
        }))
    }

    /// aireport._record_items(*labels) — [[판례 업무별 적용]] '권장 기록 항목' 중 그 이름으로 시작하는 줄
    pub(in crate::situation) fn record_items(&self, labels: &[&str]) -> Option<Vec<String>> {
        let Some(t) = self.text("판례 업무별 적용")? else {
            return Some(Vec::new());
        };
        let sec = t
            .split_once("## 권장 기록 항목")
            .map_or(t.as_str(), |(_, b)| b);
        let mut out = Vec::new();
        for ln in splitlines(sec) {
            if !ln.starts_with("- ") {
                continue;
            }
            let body = ln.trim_start_matches(['-', ' ']);
            if labels.iter().any(|x| body.starts_with(x)) {
                out.push(strip(body).to_owned());
            }
        }
        Some(out)
    }
}

pub(in crate::situation) struct Pan {
    pub stem: String,
    pub court: String,
    pub date: String,
    pub no: String,
    pub kind: String,
    pub status: String,
    pub grade: String,
    pub summary: String,
    pub apply: String,
    pub check: Vec<String>,
}

/// aireport._checks(t, scene) — '## 근무자 점검' 절에서 그 장면(### …) 아래 '- ' 줄
fn checks(t: &str, scene: &str) -> Vec<String> {
    const MARK: &str = "\n## 근무자 점검";
    let Some((_, a)) = t.split_once(MARK) else {
        return Vec::new();
    };
    let a = a.split_once('\n').map_or(a, |(_, b)| b);
    let sec = a.split_once("\n## ").map_or(a, |(x, _)| x);
    let (mut out, mut on) = (Vec::new(), false);
    for ln in splitlines(sec) {
        if let Some(h) = ln.strip_prefix("### ") {
            on = strip(h) == scene;
        } else if on && let Some(b) = ln.strip_prefix("- ") {
            out.push(strip(b).to_owned());
        }
    }
    out
}

/// 머리말 — `t.split("---", 2)[1] if t.startswith("---") else ""`
pub(in crate::situation) fn front(t: &str) -> &str {
    match t.strip_prefix("---") {
        None => "",
        Some(r) => r.split_once("---").map_or(r, |(a, _)| a),
    }
}

/// 파이썬 `str.isspace` 글자(\x1c–\x1f 포함)
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// 파이썬 `str.splitlines()` — \n \r \r\n \v \f \x1c \x1d \x1e \x85    , 끝의 빈 줄 없음
pub(in crate::situation) fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let brk = matches!(
            c,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !brk {
            continue;
        }
        out.push(&s[start..i]);
        let mut end = i + c.len_utf8();
        if c == '\r'
            && let Some((_, '\n')) = it.peek()
        {
            it.next();
            end += 1;
        }
        start = end;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// `[x.strip() for x in ln.strip().strip("|").split("|")]`(bold 면 `.replace("**", "")` 도)
fn cells(ln: &str, bold: bool) -> Vec<String> {
    strip(ln)
        .trim_matches('|')
        .split('|')
        .map(|x| {
            let x = strip(x);
            if bold {
                x.replace("**", "")
            } else {
                x.to_owned()
            }
        })
        .collect()
}

/// `set(c0) <= set("-: ")`
fn dashes(c0: &str) -> bool {
    c0.chars().all(|c| matches!(c, '-' | ':' | ' '))
}

/// `re.sub(r'\s*\(\d+\)', '', x)` — ASCII 아닌 숫자 글자가 있으면 None(파이썬 \d 는 유니코드)
fn drop_paren_num(x: &str) -> Option<String> {
    if x.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return None;
    }
    let cs: Vec<char> = x.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        // 여기서 \s*\(\d+\) 가 맞나 — \s* 는 욕심껏(그 뒤 '(' 가 와야 한다)
        let mut j = i;
        while j < cs.len() && py_space(cs[j]) {
            j += 1;
        }
        if j < cs.len() && cs[j] == '(' {
            let mut k = j + 1;
            while k < cs.len() && cs[k].is_ascii_digit() {
                k += 1;
            }
            if k > j + 1 && k < cs.len() && cs[k] == ')' {
                i = k + 1;
                continue;
            }
        }
        out.push(cs[i]);
        i += 1;
    }
    Some(out)
}

/// `re.search(r"([\d.]+)\s*mm", x)` 의 group(1) — Some(None) 은 맞지 않음, None 은 유니코드 숫자(넘김)
fn mm_num(x: &str) -> Option<Option<&str>> {
    if x.chars().any(|c| !c.is_ascii() && c.is_numeric()) {
        return None;
    }
    let b = x.as_bytes();
    let run = |c: u8| c.is_ascii_digit() || c == b'.';
    let mut i = 0;
    while i < b.len() {
        if !run(b[i]) {
            i += 1;
            continue;
        }
        let mut e = i;
        while e < b.len() && run(b[e]) {
            e += 1;
        }
        let rest = x[e..].trim_start_matches(py_space);
        if rest.starts_with("mm") {
            return Some(Some(&x[i..e]));
        }
        i = e;
    }
    Some(None)
}

/// 파이썬 float(s) — 숫자와 점 하나만(그 밖은 None — 파이썬 판 ValueError)
fn py_float(s: &str) -> Option<f64> {
    if s.matches('.').count() > 1 || !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `re.match(r"판례 (\d+) ", stem)` → int — Some(None) 은 맞지 않음, None 은 유니코드 숫자(넘김)
fn pan_num(stem: &str) -> Option<Option<i64>> {
    let Some(rest) = stem.strip_prefix("판례 ") else {
        return Some(None);
    };
    let digits: String = rest.chars().take_while(|c| c.is_numeric()).collect();
    if digits.chars().any(|c| !c.is_ascii_digit()) {
        return None;
    }
    if digits.is_empty() || !rest[digits.len()..].starts_with(' ') {
        return Some(None);
    }
    Some(Some(digits.parse().ok()?))
}

/// `re.search(r"^적용:\s*\[(.*)\]\s*$", fm, re.M)` 의 group(1)
fn applies(fm: &str) -> Option<&str> {
    let mut at = 0;
    loop {
        if let Some(rest) = fm[at..].strip_prefix("적용:") {
            let q = rest.trim_start_matches(py_space);
            if let Some(inner) = q.strip_prefix('[') {
                let line_end = inner.find('\n').unwrap_or(inner.len());
                // (.*) 욕심껏 — 뒤에서부터 ']' 를 찾아 그 뒤가 \s*$ 인지
                let line = &inner[..line_end];
                for (k, ch) in line.char_indices().rev() {
                    if ch != ']' {
                        continue;
                    }
                    let after = &inner[k + 1..];
                    let ws: &str = after.trim_start_matches(py_space);
                    let run = &after[..after.len() - ws.len()];
                    if ws.is_empty() || run.contains('\n') {
                        return Some(&inner[..k]);
                    }
                }
            }
        }
        at += fm[at..].find('\n')? + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_like_python() {
        // 파이썬 'a\nb\r\nc\rd\x0be\x1cf g\n'.splitlines()
        assert_eq!(
            splitlines("a\nb\r\nc\rd\u{0b}e\u{1c}f\u{2028}g\n"),
            vec!["a", "b", "c", "d", "e", "f", "g"]
        );
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("\n\nx"), vec!["", "", "x"]);
    }

    #[test]
    fn regex_ports_like_python() {
        // re.search(r"([\d.]+)\s*mm", x)
        assert_eq!(mm_num("누적 312.5 mm"), Some(Some("312.5")));
        assert_eq!(mm_num("3. 12mm"), Some(Some("12")));
        assert_eq!(mm_num("x .5mm"), Some(Some(".5")));
        assert_eq!(mm_num("없음"), Some(None));
        assert_eq!(mm_num("１２mm"), None);
        assert_eq!(py_float("."), None);
        assert_eq!(py_float("1.2.3"), None);
        assert_eq!(py_float("1."), Some(1.0));
        // re.sub(r'\s*\(\d+\)', '', x)
        assert_eq!(drop_paren_num("12.3억 (2)").as_deref(), Some("12.3억"));
        assert_eq!(
            drop_paren_num("a(b)(12)c ( 3)").as_deref(),
            Some("a(b)c ( 3)")
        );
        // re.match(r"판례 (\d+) ", stem)
        assert_eq!(pan_num("판례 03 하천"), Some(Some(3)));
        assert_eq!(pan_num("판례 03"), Some(None));
        assert_eq!(pan_num("판례 x"), Some(None));
        // re.search(r"^적용:\s*\[(.*)\]\s*$", fm, re.M)
        assert_eq!(
            applies("\na: 1\n적용: [대피, 통제]\nb: 2\n"),
            Some("대피, 통제")
        );
        assert_eq!(applies("적용:\n [a] \n"), Some("a"));
        assert_eq!(applies("적용: [a] b\n"), None);
        assert_eq!(applies("적용: [a] [b]  "), Some("a] [b"));
        assert_eq!(applies("x 적용: [a]"), None);
    }

    #[test]
    fn rglob_order_like_python_313() {
        // 파이썬 3.13 rglob 으로 잰 규칙: 뿌리의 글 → 아이 폴더들의 글(scandir 차례) → 마지막 아이부터 그 아이들의 글
        let dir = std::env::temp_dir().join(format!("gn-rglob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for f in [
            "a.md",
            "p/x.md",
            "p/s/y.md",
            "q/x2.md",
            "q/s/y2.md",
            "raw/k.md",
            "t.txt",
        ] {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        // 형제 폴더 차례는 scandir(readdir) 차례 — 파이썬과 같은 원시 호출로 읽는다
        let kids: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| ["p", "q", "raw"].contains(&n.as_str()))
            .collect();
        let mut want = vec!["a.md".to_owned()];
        let first = |k: &str| match k {
            "p" => "p/x.md",
            "q" => "q/x2.md",
            _ => "raw/k.md",
        };
        let deep = |k: &str| match k {
            "p" => Some("p/s/y.md"),
            "q" => Some("q/s/y2.md"),
            _ => None,
        };
        want.extend(kids.iter().map(|k| first(k).to_owned()));
        want.extend(kids.iter().rev().filter_map(|k| deep(k)).map(str::to_owned));
        let got: Vec<String> = rglob(&dir, |_, _| Some(()))
            .unwrap()
            .into_iter()
            .map(|r| r.join("/"))
            .collect();
        assert_eq!(got, want);
        let idx = index(rglob(&dir, |_, _| Some(())).unwrap()).unwrap();
        assert!(idx.iter().all(|(s, _)| s != "k"), "raw 는 뺀다");
        std::fs::write(dir.join("q/s/a.md"), "x").unwrap();
        assert!(
            index(rglob(&dir, |_, _| Some(())).unwrap()).is_none(),
            "같은 이름 둘"
        );
        std::fs::create_dir(dir.join("d.md")).unwrap();
        assert!(rglob(&dir, |_, _| Some(())).is_none(), ".md 폴더");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn checks_and_front() {
        let t = "---\nsummary: s\n---\n본문\n## 근무자 점검\n### 대피\n- 하나\n- 둘 \n### 통제\n- 셋\n## 다음\n- 넷\n";
        assert_eq!(checks(t, "대피"), vec!["하나", "둘"]);
        assert_eq!(checks(t, "통제"), vec!["셋"]);
        assert_eq!(front(t), "\nsummary: s\n");
        assert_eq!(front("---abc"), "abc");
        assert_eq!(front("abc"), "");
    }
}
