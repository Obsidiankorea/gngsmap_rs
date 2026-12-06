//! 산림청 산사태정보시스템 연결 — 파이썬 판 sansatai.Client(httpx.AsyncClient: base_url · follow_redirects · 쿠키 그릇) 그대로.
//!
//! 새 상자 없이 쿠키를 **조금만** 다룬다(사용자 결정 12-06): `Set-Cookie` 의 이름=값 · Path · Max-Age(0 이하면 지움) · Secure 만.
//! 보내는 차례는 http.cookiejar 처럼 Path 가 긴 것 먼저, 같으면 받은 차례. Domain · Expires 는 보지 않는다(한 곳만 부른다).
//! 리다이렉트는 따라가되(최대 20번 — httpx) **같은 곳(scheme · host · port)으로만** — 다른 곳이면 멈춘다(파이썬 판은 따라간다 — PORTING.md).

use std::time::Duration;

use reqwest::{Method, Url, header};

use super::super::Resp;
use crate::{cpyjson::Val, py, tide::quote_plus};

const UA: &str = "Mozilla/5.0 (gn-monitor)";
const MAX_REDIRECTS: usize = 20;

struct Cookie {
    name: String,
    value: String,
    path: String,
    secure: bool,
}

/// 계정 — `Debug` 를 붙이지 않는다(비밀번호).
pub struct Cred {
    pub id: String,
    pub pw: String,
}

pub struct Client {
    base: Url,
    cli: reqwest::Client,
    jar: Vec<Cookie>,
    pub logged: bool,
}

/// httpx 쿼리 · 폼 글(quote_plus, 차례 그대로)
pub fn form(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// http.cookiejar 의 기본 Path — 요청 경로의 마지막 `/` 앞(없으면 `/`)
fn default_path(p: &str) -> String {
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].into(),
    }
}

/// http.cookiejar DefaultCookiePolicy.path_return_ok
fn path_ok(req: &str, path: &str) -> bool {
    req == path
        || (req.starts_with(path) && (path.ends_with('/') || req[path.len()..].starts_with('/')))
}

impl Client {
    pub fn new(base: &str, verify: bool) -> Result<Self, String> {
        let base =
            Url::parse(&format!("{}/", base.trim_end_matches('/'))).map_err(|e| e.to_string())?;
        let cli = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(30))
            .danger_accept_invalid_certs(!verify)
            .user_agent(UA)
            .build()
            .map_err(|_| "HTTP 연결을 만들지 못했다".to_owned())?;
        Ok(Self {
            base,
            cli,
            jar: Vec::new(),
            logged: false,
        })
    }

    fn same_origin(&self, u: &Url) -> bool {
        u.scheme() == self.base.scheme()
            && u.host_str() == self.base.host_str()
            && u.port_or_known_default() == self.base.port_or_known_default()
    }

    /// httpx base_url 잇기 — `base + path.lstrip("/")`
    fn url(&self, path: &str, query: Option<&str>) -> Result<Url, String> {
        let mut s = format!("{}{}", self.base, path.trim_start_matches('/'));
        if let Some(q) = query.filter(|q| !q.is_empty()) {
            s.push('?');
            s.push_str(q);
        }
        Url::parse(&s).map_err(|e| e.to_string())
    }

    fn cookie_header(&self, u: &Url) -> Option<String> {
        let https = u.scheme() == "https";
        let mut c: Vec<&Cookie> = self
            .jar
            .iter()
            .filter(|c| path_ok(u.path(), &c.path) && (https || !c.secure))
            .collect();
        c.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        (!c.is_empty()).then(|| {
            c.iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    fn keep_cookies(&mut self, u: &Url, set: &[String]) {
        for raw in set {
            let mut parts = raw.split(';');
            let Some((name, value)) = parts.next().and_then(|nv| nv.split_once('=')) else {
                continue;
            };
            let (name, value) = (name.trim().to_owned(), value.trim().to_owned());
            if name.is_empty() {
                continue;
            }
            let (mut path, mut secure, mut gone) = (None, false, false);
            for a in parts {
                let (k, v) = a.split_once('=').unwrap_or((a, ""));
                match k.trim().to_ascii_lowercase().as_str() {
                    "path" if v.trim().starts_with('/') => path = Some(v.trim().to_owned()),
                    "secure" => secure = true,
                    "max-age" => gone = v.trim().parse::<i64>().is_ok_and(|n| n <= 0),
                    _ => {}
                }
            }
            let path = path.unwrap_or_else(|| default_path(u.path()));
            if gone {
                self.jar.retain(|c| !(c.name == name && c.path == path));
                continue;
            }
            match self
                .jar
                .iter_mut()
                .find(|c| c.name == name && c.path == path)
            {
                Some(c) => {
                    c.value = value;
                    c.secure = secure;
                }
                None => self.jar.push(Cookie {
                    name,
                    value,
                    path,
                    secure,
                }),
            }
        }
    }

    /// 요청 하나(리다이렉트를 따라) — (마지막 응답, 그 주소). Err 는 httpx 예외의 str.
    async fn send(
        &mut self,
        method: Method,
        url: Url,
        body: Option<String>,
    ) -> Result<(Resp, Url), String> {
        // 폼 머리(Content-Type)는 리다이렉트로 GET 이 되어도 남는다 — httpx _redirect_headers 는 Content-Length 만 뗀다
        let form_ct = body.is_some();
        let (mut method, mut url, mut body) = (method, url, body);
        for _ in 0..=MAX_REDIRECTS {
            let mut rq = self.cli.request(method.clone(), url.clone());
            if let Some(c) = self.cookie_header(&url) {
                rq = rq.header(header::COOKIE, c);
            }
            if form_ct {
                rq = rq.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
            }
            if let Some(b) = &body {
                rq = rq.body(b.clone());
            }
            let r = super::super::fetch(rq, false).await?;
            self.keep_cookies(&url, &r.cookies);
            let redirect = matches!(r.status, 301 | 302 | 303 | 307 | 308);
            let Some(loc) = r.location.clone().filter(|_| redirect) else {
                return Ok((r, url));
            };
            let next = url.join(&loc).map_err(|e| e.to_string())?;
            if !self.same_origin(&next) {
                return Err(format!(
                    "다른 곳으로 넘기는 답({}) — Rust 판은 따라가지 않는다",
                    next.host_str().unwrap_or("?")
                ));
            }
            // httpx _redirect_method — 303 은 GET, 302 · 301 의 POST 도 GET(본문을 버린다)
            if r.status == 303 && method != Method::HEAD
                || (matches!(r.status, 301 | 302) && method == Method::POST)
            {
                method = Method::GET;
                body = None;
            }
            url = next;
        }
        Err("Exceeded maximum allowed redirects.".into())
    }

    /// `c.get(path, **params)` — raise_for_status 까지(파이썬 판 Client.get).
    pub async fn get(&mut self, path: &str, params: &[(&str, String)]) -> Result<Resp, String> {
        let u = self.url(path, Some(&form(params)))?;
        let (r, last) = self.send(Method::GET, u, None).await?;
        super::super::raise_for_status(&r, last.as_str())?;
        Ok(r)
    }

    /// `self._c.get(path)` — 상태를 보지 않는다
    async fn get_any(&mut self, path: &str) -> Result<Resp, String> {
        let u = self.url(path, None)?;
        Ok(self.send(Method::GET, u, None).await?.0)
    }

    /// `self._c.post(path, data=…)` + raise_for_status
    async fn post_form(&mut self, path: &str, data: &[(&str, String)]) -> Result<Resp, String> {
        let u = self.url(path, None)?;
        let body = (!data.is_empty()).then(|| form(data));
        let (r, last) = self.send(Method::POST, u, body).await?;
        super::super::raise_for_status(&r, last.as_str())?;
        Ok(r)
    }

    /// 파이썬 판 Client.login — 세션 쿠키 → 아이디 · 비밀번호 → 메뉴 JSON(목록이면 로그인).
    pub async fn login(&mut self, cred: Option<&Cred>) -> Result<(), String> {
        let Some(cred) = cred else {
            return Err(
                "산사태정보시스템 계정이 없다 — 설정 › API 키의 SANSATAI_ID · SANSATAI_PW".into(),
            );
        };
        self.get_any("/login.do").await?;
        self.post_form(
            "/login.do",
            &[("userId", cred.id.clone()), ("userPwd", cred.pw.clone())],
        )
        .await?;
        let chk = self.get_any("/dgt/api/common/menu.do").await?;
        let ok = matches!(crate::reports::loads_bytes(&chk.body), Ok(Val::List(_)));
        if !ok {
            return Err(
                "로그인 실패 — 아이디 · 비밀번호를 확인한다(5회 틀리면 잠길 수 있다)".into(),
            );
        }
        self.logged = true;
        Ok(())
    }

    /// 파이썬 판 Client.post — JSON 이 아니면(로그인 화면 등) 로그인하지 않았을 때만 한 번 로그인하고 다시.
    pub async fn post(
        &mut self,
        path: &str,
        data: &[(&str, String)],
        cred: Option<&Cred>,
    ) -> Result<Val, String> {
        for attempt in 0..2 {
            let r = self.post_form(path, data).await?;
            match crate::reports::loads_bytes(&r.body) {
                Ok(v) => return Ok(v),
                Err(_) => {
                    if attempt > 0 || self.logged {
                        let t = r.text();
                        return Err(format!(
                            "{path} — JSON 이 아닌 답: {}",
                            py::head(py::strip(&t), 60)
                        ));
                    }
                    self.login(cred).await?;
                }
            }
        }
        Err(format!("{path} — JSON 이 아닌 답"))
    }
}

/// `x or []` 를 도는 자리 — 목록의 dict 만. 파이썬 판이 AttributeError · TypeError 를 낼 꼴은 그 글로 Err.
pub fn rows(v: Option<&Val>) -> Result<Vec<&Val>, String> {
    match v {
        None => Ok(Vec::new()),
        Some(x) if !x.truthy() => Ok(Vec::new()),
        Some(Val::List(l)) => {
            for r in l {
                if !matches!(r, Val::Obj(_)) {
                    return Err(format!("'{}' object has no attribute 'get'", r.type_name()));
                }
            }
            Ok(l.iter().collect())
        }
        // dict · 글을 돌면 글(열쇠 · 글자)이 나온다
        Some(Val::Obj(_) | Val::Str(_)) => Err("'str' object has no attribute 'get'".into()),
        Some(x) => Err(format!("'{}' object is not iterable", x.type_name())),
    }
}

/// `j.get(k)` — j 가 dict 가 아니면 AttributeError
pub fn jget<'a>(j: &'a Val, k: &str) -> Result<Option<&'a Val>, String> {
    match j {
        Val::Obj(_) => Ok(j.get(k)),
        v => Err(format!("'{}' object has no attribute 'get'", v.type_name())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_paths_like_cookiejar() {
        assert_eq!(default_path("/dgt/api/common/menu.do"), "/dgt/api/common");
        assert_eq!(default_path("/login.do"), "/");
        assert!(path_ok("/a/b", "/a"));
        assert!(path_ok("/a/", "/a/"));
        assert!(!path_ok("/ab", "/a"));
        let mut c = Client::new("http://127.0.0.1:9", false).unwrap();
        let u = Url::parse("http://127.0.0.1:9/dgt/x.do").unwrap();
        c.keep_cookies(
            &u,
            &[
                "JSESSIONID=abc; Path=/; HttpOnly".into(),
                "deep=1".into(),
                "sec=2; Path=/; Secure".into(),
                "WMONID=w; path=/".into(),
            ],
        );
        assert_eq!(
            c.cookie_header(&Url::parse("http://127.0.0.1:9/dgt/y.do").unwrap())
                .as_deref(),
            Some("deep=1; JSESSIONID=abc; WMONID=w")
        );
        c.keep_cookies(
            &u,
            &[
                "JSESSIONID=new; Path=/".into(),
                "WMONID=; Max-Age=0; Path=/".into(),
            ],
        );
        assert_eq!(
            c.cookie_header(&Url::parse("http://127.0.0.1:9/login.do").unwrap())
                .as_deref(),
            Some("JSESSIONID=new")
        );
        assert_eq!(
            form(&[("a b", "p+&/~*".into()), ("x", String::new())]),
            "a+b=p%2B%26%2F~%2A&x="
        );
    }
}
