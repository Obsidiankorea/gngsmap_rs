//! 기상청 500m 격자 NetCDF(HDF5) — 파이썬 판 `grid_rain.parse_nc`(h5py) 자리의 **좁은** 리더.
//!
//! 기상청 파일(netCDF-C 4.6.2 · HDF5 1.8.21 이 쓴 것)의 꼴만 읽는다:
//! superblock v0(8바이트 주소 · 길이) → 뿌리 객체 머리 v2(OHDR · OCHK) → 링크는 머리 안(compact),
//! 속성은 머리 안(compact) 또는 fractal heap + v2 B-tree 이름 색인(dense, 깊이 0),
//! `data` 는 chunked(layout v3, B-tree v1 색인) · 필터 shuffle · deflate, 값은 정수 · IEEE 실수.
//! 그 밖의 꼴(다른 superblock · 머리 v1 · 공유 메시지 · 다른 필터 · 빈 조각인데 채움 값이 불분명 …)은
//! 짐작하지 않고 [`Bad::Unsupported`] — 부른 쪽이 아무것도 저장하지 않고 멈춘다.
//! 메타데이터 체크섬(lookup3)은 모두 확인한다.

use std::collections::{BTreeMap, HashMap};

/// 파이썬 판이 확인하는 전역 속성(grid_rain.FRAME) — 차례도 같다
/// (이름, 값, 파이썬 판이 쓰는 값 글 — 880 · 2049 는 int)
pub const FRAME: [(&str, f64, &str); 7] = [
    ("map_sx", 880.0, "880"),
    ("map_sy", 1540.0, "1540"),
    ("map_slon", 126.0, "126.0"),
    ("map_slat", 38.0, "38.0"),
    ("grid_size", 0.5, "0.5"),
    ("grid_nx", 2049.0, "2049"),
    ("grid_ny", 2049.0, "2049"),
];
pub const N: usize = 2049;

/// 읽다 멈춘 까닭
#[derive(Debug, PartialEq)]
pub enum Bad {
    /// 파이썬 판이 `KmaError` 로 내는 글(격자 틀 · 크기)
    Kma(String),
    /// 파이썬 판(h5py)과 같은 값을 장담할 수 없는 꼴
    Unsupported(&'static str),
}

type R<T> = Result<T, Bad>;

fn no<T>(why: &'static str) -> R<T> {
    Err(Bad::Unsupported(why))
}

const UNDEF: u64 = u64::MAX;

/// 바이트 읽개 — 넘어가면 '잘렸다'
struct Cur<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Cur<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|&e| e <= self.b.len());
        let Some(end) = end else {
            return no("HDF5 구조가 잘렸다");
        };
        let s = &self.b[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn uint(&mut self, n: usize) -> R<u64> {
        let s = self.take(n)?;
        Ok(s.iter()
            .rev()
            .fold(0u64, |acc, &x| (acc << 8) | u64::from(x)))
    }
    fn u16(&mut self) -> R<u16> {
        Ok(self.uint(2)? as u16)
    }
    fn u32(&mut self) -> R<u32> {
        Ok(self.uint(4)? as u32)
    }
    fn u64(&mut self) -> R<u64> {
        self.uint(8)
    }
    fn rest(&self) -> usize {
        self.b.len() - self.p
    }
}

/// HDF5 메타데이터 체크섬 — Bob Jenkins lookup3 `hashlittle`(초깃값 0)
pub fn lookup3(k: &[u8]) -> u32 {
    let rot = |x: u32, n: u32| x.rotate_left(n);
    let mut a = 0xdead_beef_u32.wrapping_add(k.len() as u32);
    let (mut b, mut c) = (a, a);
    let w = |s: &[u8]| -> u32 {
        s.iter().enumerate().fold(0u32, |acc, (i, &x)| {
            acc.wrapping_add(u32::from(x) << (8 * i))
        })
    };
    let mut k = k;
    while k.len() > 12 {
        a = a.wrapping_add(w(&k[0..4]));
        b = b.wrapping_add(w(&k[4..8]));
        c = c.wrapping_add(w(&k[8..12]));
        a = a.wrapping_sub(c) ^ rot(c, 4);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ rot(a, 6);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ rot(b, 8);
        b = b.wrapping_add(a);
        a = a.wrapping_sub(c) ^ rot(c, 16);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ rot(a, 19);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ rot(b, 4);
        b = b.wrapping_add(a);
        k = &k[12..];
    }
    if k.is_empty() {
        return c;
    }
    a = a.wrapping_add(w(&k[..k.len().min(4)]));
    if k.len() > 4 {
        b = b.wrapping_add(w(&k[4..k.len().min(8)]));
    }
    if k.len() > 8 {
        c = c.wrapping_add(w(&k[8..]));
    }
    c ^= b;
    c = c.wrapping_sub(rot(b, 14));
    a ^= c;
    a = a.wrapping_sub(rot(c, 11));
    b ^= a;
    b = b.wrapping_sub(rot(a, 25));
    c ^= b;
    c = c.wrapping_sub(rot(b, 16));
    a ^= c;
    a = a.wrapping_sub(rot(c, 4));
    b ^= a;
    b = b.wrapping_sub(rot(a, 14));
    c ^= b;
    c.wrapping_sub(rot(b, 24))
}

/// 숫자 형(속성 · 자료)
#[derive(Debug, Clone, Copy, PartialEq)]
enum Num {
    Int { size: usize, signed: bool, be: bool },
    Float { size: usize, be: bool },
}

impl Num {
    fn size(self) -> usize {
        match self {
            Num::Int { size, .. } | Num::Float { size, .. } => size,
        }
    }

    /// 한 값 — numpy `astype("f8")` 와 같게(정수는 가장 가까운 f64)
    fn get(self, b: &[u8]) -> f64 {
        let n = self.size();
        let be = matches!(
            self,
            Num::Int { be: true, .. } | Num::Float { be: true, .. }
        );
        let mut buf = [0u8; 8];
        if be {
            for (i, &x) in b[..n].iter().rev().enumerate() {
                buf[i] = x;
            }
        } else {
            buf[..n].copy_from_slice(&b[..n]);
        }
        let u = u64::from_le_bytes(buf);
        match self {
            Num::Int { signed: false, .. } => u as f64,
            Num::Int { size, .. } => {
                let sh = 64 - 8 * size as u32;
                (((u << sh) as i64) >> sh) as f64
            }
            Num::Float { size: 4, .. } => f64::from(f32::from_bits(u as u32)),
            Num::Float { .. } => f64::from_bits(u),
        }
    }
}

/// 형 메시지 — 정수 · IEEE 실수만(그 밖은 None)
fn datatype(b: &[u8]) -> R<Option<Num>> {
    let mut c = Cur::new(b);
    let cv = c.u8()?;
    let (class, version) = (cv & 0x0f, cv >> 4);
    let bits = c.uint(3)? as u32;
    let size = c.u32()? as usize;
    if version != 1 {
        return Ok(None);
    }
    match class {
        0 => {
            if bits & !0b1001 != 0 || ![1, 2, 4, 8].contains(&size) {
                return Ok(None);
            }
            let (off, prec) = (c.u16()?, c.u16()?);
            if off != 0 || usize::from(prec) != size * 8 {
                return Ok(None);
            }
            Ok(Some(Num::Int {
                size,
                signed: bits & 8 != 0,
                be: bits & 1 != 0,
            }))
        }
        1 => {
            // 바이트 차례(0 · 6번 비트), 채움 비트 없음, 가수 정규화 2(맨 앞 1 숨김), 부호 자리
            let be = bits & 1 != 0;
            if bits & 0xc0 != 0 || bits & 0x0e != 0 || (bits >> 4) & 3 != 2 || bits >> 16 != 0 {
                return Ok(None);
            }
            let sign = (bits >> 8) & 0xff;
            let props = (
                c.u16()?,
                c.u16()?,
                c.u8()?,
                c.u8()?,
                c.u8()?,
                c.u8()?,
                c.u32()?,
            );
            let ok = match size {
                4 => sign == 31 && props == (0, 32, 23, 8, 0, 23, 127),
                8 => sign == 63 && props == (0, 64, 52, 11, 0, 52, 1023),
                _ => false,
            };
            Ok(ok.then_some(Num::Float { size, be }))
        }
        _ => Ok(None),
    }
}

/// 공간 메시지 — None 은 null 공간, 빈 목록은 스칼라
fn dataspace(b: &[u8]) -> R<Option<Vec<u64>>> {
    let mut c = Cur::new(b);
    let version = c.u8()?;
    let rank = usize::from(c.u8()?);
    let flags = c.u8()?;
    if flags & !1 != 0 {
        return no("공간 메시지에 순열 표지");
    }
    match version {
        1 => {
            c.take(5)?;
        }
        2 => match c.u8()? {
            0 if rank == 0 => return Ok(Some(Vec::new())),
            1 => {}
            2 if rank == 0 => return Ok(None),
            _ => return no("공간 메시지 종류"),
        },
        _ => return no("공간 메시지 판"),
    }
    let dims = (0..rank).map(|_| c.u64()).collect::<R<Vec<_>>>()?;
    Ok(Some(dims))
}

/// 속성 하나(아직 풀지 않은 것)
struct Attr<'a> {
    dt: &'a [u8],
    ds: &'a [u8],
    data: &'a [u8],
}

fn attr_msg(b: &[u8]) -> R<(String, Attr<'_>)> {
    let mut c = Cur::new(b);
    let version = c.u8()?;
    let flags = c.u8()?;
    let (nl, tl, sl) = (
        usize::from(c.u16()?),
        usize::from(c.u16()?),
        usize::from(c.u16()?),
    );
    let pad = |n: usize| if version == 1 { n.div_ceil(8) * 8 } else { n };
    match version {
        1 => {}
        2 => {}
        3 => {
            c.u8()?; // 이름 글자판(ASCII · UTF-8)
        }
        _ => return no("속성 메시지 판"),
    }
    if flags != 0 && version != 1 {
        return no("공유 형 · 공간을 쓰는 속성");
    }
    let name = c.take(pad(nl))?;
    if nl == 0 || name[nl - 1] != 0 || name[..nl - 1].contains(&0) {
        return no("속성 이름");
    }
    let name = std::str::from_utf8(&name[..nl - 1])
        .map_err(|_| Bad::Unsupported("속성 이름이 UTF-8 이 아니다"))?
        .to_string();
    let dt = &c.take(pad(tl))?[..tl];
    let ds = &c.take(pad(sl))?[..sl];
    let data = c.take(c.rest())?;
    Ok((name, Attr { dt, ds, data }))
}

/// `float(np.ravel(attr)[0])` — 숫자 속성의 첫 값. 숫자가 아니거나 비었으면 Unsupported.
fn attr_first(a: &Attr<'_>) -> R<f64> {
    let Some(t) = datatype(a.dt)? else {
        return no("숫자가 아닌 격자 속성");
    };
    let Some(dims) = dataspace(a.ds)? else {
        return no("빈(null) 격자 속성");
    };
    if dims.contains(&0) {
        return no("값이 없는 격자 속성");
    }
    if a.data.len() < t.size() {
        return no("격자 속성 값이 잘렸다");
    }
    Ok(t.get(a.data))
}

/// 파일 — superblock 이 말한 끝(eof)까지만 본다
struct H5<'a> {
    b: &'a [u8],
}

/// 객체 머리 v2 의 메시지 하나
struct Msg<'a> {
    typ: u8,
    data: &'a [u8],
}

impl<'a> H5<'a> {
    fn open(body: &'a [u8]) -> R<Self> {
        let mut c = Cur::new(body);
        if c.take(8)? != b"\x89HDF\r\n\x1a\n" {
            return no("HDF5 서명");
        }
        // 판 0, 빈자리 판 0, 뿌리 기호표 판 0, 0, 공유 머리 판 0, 주소 8, 길이 8, 0
        if c.take(8)? != [0, 0, 0, 0, 0, 8, 8, 0] {
            return no("superblock 판 · 주소 크기(v0 · 8바이트만 읽는다)");
        }
        c.take(4)?; // 기호표 K
        if c.u32()? != 0 {
            return no("superblock 표지");
        }
        let base = c.u64()?;
        let _free = c.u64()?;
        let eof = c.u64()?;
        let driver = c.u64()?;
        if base != 0 || driver != UNDEF {
            return no("superblock 바탕 주소 · 드라이버 정보");
        }
        let eof = usize::try_from(eof).map_err(|_| Bad::Unsupported("파일 끝 주소"))?;
        if eof > body.len() {
            return no("파일이 superblock 이 말한 끝보다 짧다(잘림)");
        }
        let h = Self { b: &body[..eof] };
        Ok(h)
    }

    fn root(body: &[u8]) -> R<u64> {
        let mut c = Cur::new(body);
        c.take(64)?;
        let addr = c.u64()?;
        if c.u32()? != 0 {
            return no("뿌리 기호표 칸의 캐시 종류");
        }
        Ok(addr)
    }

    fn at(&self, addr: u64, len: usize) -> R<&'a [u8]> {
        let a = usize::try_from(addr).map_err(|_| Bad::Unsupported("주소"))?;
        match a.checked_add(len) {
            Some(e) if e <= self.b.len() => Ok(&self.b[a..e]),
            _ => no("파일 밖을 가리키는 주소"),
        }
    }

    /// 서명 · 체크섬을 확인한 블록(체크섬은 마지막 4바이트)
    fn block(&self, addr: u64, len: usize, sig: &[u8; 4]) -> R<&'a [u8]> {
        let b = self.at(addr, len)?;
        if &b[..4] != sig {
            return no("HDF5 블록 서명");
        }
        let (body, sum) = b.split_at(len - 4);
        if lookup3(body) != u32::from_le_bytes(sum.try_into().expect("4")) {
            return no("HDF5 체크섬이 맞지 않는다");
        }
        Ok(body)
    }

    /// 객체 머리 v2 의 메시지 전부(이어지는 OCHK 까지)
    fn header(&self, addr: u64) -> R<Vec<Msg<'a>>> {
        let head = self.at(addr, 6)?;
        if &head[..4] != b"OHDR" || head[4] != 2 {
            return no("객체 머리 v2(OHDR)만 읽는다");
        }
        let flags = head[5];
        if flags & 0xc0 != 0 {
            return no("객체 머리 표지");
        }
        let mut pre = 6;
        if flags & 0x20 != 0 {
            pre += 16;
        }
        if flags & 0x10 != 0 {
            pre += 4;
        }
        let sz = 1usize << (flags & 3);
        let n = Cur::new(self.at(addr.saturating_add(pre as u64), sz)?).uint(sz)?;
        let total = usize::try_from(n)
            .ok()
            .and_then(|n| n.checked_add(pre + sz + 4))
            .ok_or(Bad::Unsupported("머리 크기"))?;
        let body = self.block(addr, total, b"OHDR")?;
        let order = flags & 4 != 0;
        let mut out = Vec::new();
        let mut todo = vec![&body[pre + sz..]];
        let mut seen = 0;
        while let Some(chunk) = todo.pop() {
            seen += 1;
            if seen > 64 {
                return no("이어진 머리 덩이가 너무 많다");
            }
            let mut c = Cur::new(chunk);
            let hs = if order { 6 } else { 4 };
            let mut conts = Vec::new();
            while c.rest() >= hs {
                let typ = c.u8()?;
                let size = usize::from(c.u16()?);
                let mflags = c.u8()?;
                if order {
                    c.u16()?;
                }
                let data = c.take(size)?;
                if mflags & 0x02 != 0 {
                    return no("공유 메시지(SOHM)");
                }
                match typ {
                    0x10 => {
                        let mut d = Cur::new(data);
                        let (a, l) = (d.u64()?, d.u64()?);
                        let l = usize::try_from(l).map_err(|_| Bad::Unsupported("머리 덩이"))?;
                        if l < 8 {
                            return no("머리 덩이 크기");
                        }
                        conts.push(&self.block(a, l, b"OCHK")?[4..]);
                    }
                    // 그냥 넘겨도 되는 것: 빈칸 · 옛 채움 값 · 그룹 정보 · 주석 · 시각들 · B-tree K · 참조 수
                    0x00 | 0x04 | 0x0a | 0x0d | 0x0e | 0x12 | 0x13 | 0x16 => {}
                    0x01 | 0x02 | 0x03 | 0x05 | 0x06 | 0x08 | 0x0b | 0x0c | 0x15 => {
                        out.push(Msg { typ, data });
                    }
                    _ => return no("모르는 객체 머리 메시지"),
                }
            }
            // 덩이 차례대로 — 먼저 나온 것부터
            todo.extend(conts.into_iter().rev());
        }
        Ok(out)
    }

    /// 속성 전부(머리 안 + dense) — 이름 → 속성. 같은 이름이 둘이면 Unsupported.
    fn attrs(&self, msgs: &[Msg<'a>]) -> R<HashMap<String, Attr<'a>>> {
        let mut out = HashMap::new();
        let mut put = |name: String, a: Attr<'a>| {
            if out.insert(name, a).is_some() {
                return no("같은 이름의 속성이 둘");
            }
            Ok(())
        };
        for m in msgs {
            match m.typ {
                0x0c => {
                    let (n, a) = attr_msg(m.data)?;
                    put(n, a)?;
                }
                0x15 => {
                    let mut c = Cur::new(m.data);
                    if c.u8()? != 0 {
                        return no("속성 정보 판");
                    }
                    let flags = c.u8()?;
                    if flags & 1 != 0 {
                        c.u16()?;
                    }
                    let heap = c.u64()?;
                    let name_bt = c.u64()?;
                    if heap == UNDEF {
                        continue;
                    }
                    for id in self.btree2_attr_ids(name_bt)? {
                        let (n, a) = attr_msg(self.heap_object(heap, id)?)?;
                        put(n, a)?;
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }

    /// v2 B-tree(속성 이름 색인, 종류 8)의 heap ID 들 — 뿌리가 잎인 것만
    fn btree2_attr_ids(&self, addr: u64) -> R<Vec<&'a [u8]>> {
        let h = self.block(addr, 38, b"BTHD")?;
        let mut c = Cur::new(&h[4..]);
        let (version, typ) = (c.u8()?, c.u8()?);
        let _node = c.u32()?;
        let rec = usize::from(c.u16()?);
        let depth = c.u16()?;
        c.take(2)?;
        let root = c.u64()?;
        let nrec = usize::from(c.u16()?);
        let total = c.u64()?;
        if version != 0 || typ != 8 || rec != 17 {
            return no("속성 이름 색인 B-tree 꼴");
        }
        if depth != 0 || total != nrec as u64 {
            return no("속성이 많아 B-tree 가 깊다");
        }
        if nrec == 0 {
            return Ok(Vec::new());
        }
        let leaf = self.block(root, 6 + nrec * rec + 4, b"BTLF")?;
        if leaf[4] != 0 || leaf[5] != 8 {
            return no("B-tree 잎 꼴");
        }
        let mut ids = Vec::new();
        for r in leaf[6..].chunks(rec) {
            if r[8] & 0x02 != 0 {
                return no("공유 속성 메시지");
            }
            ids.push(&r[..8]);
        }
        Ok(ids)
    }

    /// fractal heap 의 관리 객체 하나(직접 블록에 든 것만)
    fn heap_object(&self, addr: u64, id: &[u8]) -> R<&'a [u8]> {
        let probe = self.at(addr, 5)?;
        if &probe[..4] != b"FRHP" || probe[4] != 0 {
            return no("fractal heap 머리");
        }
        let hdr = self.block(addr, 146, b"FRHP")?;
        let mut c = Cur::new(&hdr[5..]);
        let id_len = usize::from(c.u16()?);
        let filt = c.u16()?;
        let flags = c.u8()?;
        let max_man = c.u32()?;
        for _ in 0..12 {
            c.u64()?; // 큰 · 작은 객체 · 빈자리 통계(읽기에는 안 쓴다)
        }
        let width = u64::from(c.u16()?);
        let start = c.u64()?;
        let max_direct = c.u64()?;
        let max_heap_bits = u32::from(c.u16()?);
        let _start_rows = c.u16()?;
        let root = c.u64()?;
        let rows = u64::from(c.u16()?);
        if filt != 0 {
            return no("필터를 쓰는 fractal heap");
        }
        if !start.is_power_of_two()
            || !max_direct.is_power_of_two()
            || max_direct < start
            || width == 0
            || !(1..=64).contains(&max_heap_bits)
        {
            return no("fractal heap 표 꼴");
        }
        let off_size = max_heap_bits.div_ceil(8) as usize;
        let dir_off_size = max_direct.trailing_zeros().div_ceil(8) as usize;
        let enc = |l: u64| (63 - l.max(1).leading_zeros()) as usize / 8 + 1;
        let len_size = dir_off_size.min(enc(u64::from(max_man)));
        if id.len() != id_len || 1 + off_size + len_size > id_len {
            return no("heap ID 길이");
        }
        let mut ic = Cur::new(id);
        let kind = ic.u8()?;
        if kind != 0 {
            return no("관리 객체가 아닌 heap ID(큰 · 작은 객체)");
        }
        let off = ic.uint(off_size)?;
        let len =
            usize::try_from(ic.uint(len_size)?).map_err(|_| Bad::Unsupported("heap 객체 길이"))?;
        let csum = flags & 0x02 != 0;
        // 직접 블록 하나 찾기 — (블록 주소, 블록 크기, 블록 시작 오프셋)
        let (baddr, bsize, boff) = if rows == 0 {
            (root, start, 0)
        } else {
            let max_rows = u64::from(max_direct.trailing_zeros() - start.trailing_zeros()) + 2;
            if rows > max_rows {
                return no("간접 블록이 겹친 fractal heap");
            }
            let row_size = |r: u64| if r == 0 { start } else { start << (r - 1) };
            let ib_len = 4 + 1 + 8 + off_size + (rows * width) as usize * 8 + 4;
            let ib = self.block(root, ib_len, b"FHIB")?;
            let mut ic = Cur::new(&ib[4..]);
            if ic.u8()? != 0 || ic.u64()? != addr || ic.uint(off_size)? != 0 {
                return no("fractal heap 간접 블록 머리");
            }
            let mut base = 0u64;
            let mut found = None;
            for r in 0..rows {
                let s = row_size(r);
                for _col in 0..width {
                    let a = ic.u64()?;
                    let end = base.checked_add(s).ok_or(Bad::Unsupported("heap 크기"))?;
                    if found.is_none() && off >= base && off < end {
                        found = Some((a, s, base));
                    }
                    base = end;
                }
            }
            match found {
                Some(f) if f.0 != UNDEF => f,
                _ => return no("heap 객체가 든 블록이 없다"),
            }
        };
        let bsize = usize::try_from(bsize).map_err(|_| Bad::Unsupported("블록 크기"))?;
        let blk = self.at(baddr, bsize)?;
        let mut bc = Cur::new(blk);
        if bc.take(4)? != b"FHDB"
            || bc.u8()? != 0
            || bc.u64()? != addr
            || bc.uint(off_size)? != boff
        {
            return no("fractal heap 직접 블록 머리");
        }
        if csum {
            let at = bc.p;
            let want = bc.u32()?;
            let mut img = blk.to_vec();
            img[at..at + 4].fill(0);
            if lookup3(&img) != want {
                return no("HDF5 체크섬이 맞지 않는다(heap 블록)");
            }
        }
        let rel = usize::try_from(off - boff).map_err(|_| Bad::Unsupported("heap 오프셋"))?;
        if rel < bc.p || rel.checked_add(len).is_none_or(|e| e > bsize) {
            return no("heap 객체 자리");
        }
        Ok(&blk[rel..rel + len])
    }

    /// 머리 안 링크(compact)에서 하드 링크 주소
    fn link(&self, msgs: &[Msg<'a>], want: &str) -> R<Option<u64>> {
        let mut found = None;
        for m in msgs {
            match m.typ {
                0x02 => {
                    let mut c = Cur::new(m.data);
                    if c.u8()? != 0 {
                        return no("링크 정보 판");
                    }
                    let flags = c.u8()?;
                    if flags & 1 != 0 {
                        c.u64()?;
                    }
                    if c.u64()? != UNDEF {
                        return no("링크가 dense(fractal heap)에 있다");
                    }
                }
                0x06 => {
                    let mut c = Cur::new(m.data);
                    if c.u8()? != 1 {
                        return no("링크 메시지 판");
                    }
                    let flags = c.u8()?;
                    let ltype = if flags & 0x08 != 0 { c.u8()? } else { 0 };
                    if flags & 0x04 != 0 {
                        c.u64()?;
                    }
                    if flags & 0x10 != 0 {
                        c.u8()?;
                    }
                    let nl = c.uint(1 << (flags & 3))?;
                    let name =
                        c.take(usize::try_from(nl).map_err(|_| Bad::Unsupported("링크 이름"))?)?;
                    if name == want.as_bytes() {
                        if ltype != 0 {
                            return no("하드 링크가 아닌 data");
                        }
                        if found.replace(c.u64()?).is_some() {
                            return no("같은 이름의 링크가 둘");
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(found)
    }
}

/// 채움 값 메시지 — 정해진 값이면 그 바이트, 아니면 None(빈 조각을 만나면 멈춘다).
/// 쓰는 때(fill time): 0 alloc · 1 never · 2 ifset — never 면 빈 조각 값이 정해지지 않은 것으로 본다.
fn fill_value(b: &[u8], size: usize) -> R<Option<Vec<u8>>> {
    let mut c = Cur::new(b);
    let v = c.u8()?;
    let defined = match v {
        1 | 2 => {
            c.u8()?;
            let write = c.u8()?;
            let def = c.u8()?;
            write != 1 && def == 1
        }
        3 => {
            let f = c.u8()?;
            (f >> 2) & 3 != 1 && f & 0x20 != 0 && f & 0x10 == 0
        }
        _ => return no("채움 값 판"),
    };
    if !defined {
        return Ok(None);
    }
    let n = c.u32()? as usize;
    (n == size)
        .then(|| c.take(n).map(<[u8]>::to_vec))
        .transpose()
}

/// 필터(shuffle 2 · deflate 1)를 쓴 차례대로. shuffle 의 값 크기는 자료 형 크기여야 한다.
fn filters(b: &[u8], el: usize) -> R<Vec<u16>> {
    let mut c = Cur::new(b);
    let v = c.u8()?;
    let n = c.u8()?;
    if v == 1 {
        c.take(6)?;
    } else if v != 2 {
        return no("필터 메시지 판");
    }
    let mut out = Vec::new();
    for _ in 0..n {
        let id = c.u16()?;
        let nl = if v == 1 || id >= 256 {
            usize::from(c.u16()?)
        } else {
            0
        };
        let _flags = c.u16()?;
        let nv = usize::from(c.u16()?);
        c.take(if v == 1 { nl.div_ceil(8) * 8 } else { nl })?;
        let vals = (0..nv).map(|_| c.u32()).collect::<R<Vec<_>>>()?;
        if id == 2 && vals.first().is_some_and(|&s| s as usize != el) {
            return no("shuffle 값 크기가 자료 형과 다르다");
        }
        if v == 1 && nv % 2 == 1 {
            c.take(4)?;
        }
        if id != 1 && id != 2 {
            return no("shuffle · deflate 밖의 필터");
        }
        out.push(id);
    }
    Ok(out)
}

fn inflate(src: &[u8], want: usize) -> R<Vec<u8>> {
    let mut d = flate2::Decompress::new(true);
    let mut out = Vec::with_capacity(want + 1);
    match d.decompress_vec(src, &mut out, flate2::FlushDecompress::Finish) {
        Ok(flate2::Status::StreamEnd) if out.len() == want => Ok(out),
        _ => no("deflate 조각을 풀어 낸 크기가 맞지 않는다"),
    }
}

fn unshuffle(src: &[u8], el: usize) -> Vec<u8> {
    let n = src.len() / el;
    let mut out = vec![0u8; src.len()];
    for j in 0..el {
        for i in 0..n {
            out[i * el + j] = src[j * n + i];
        }
    }
    out[n * el..].copy_from_slice(&src[n * el..]);
    out
}

/// grid_rain.parse_nc — 2049×2049 ㎜(행은 HDF5 첫 차원), 결측(원값 −9000 이하)은 NaN.
pub fn parse_nc(body: &[u8]) -> R<Vec<f64>> {
    let h = H5::open(body)?;
    let root = h.header(H5::root(h.b)?)?;
    let gattrs = h.attrs(&root)?;
    for (k, want, want_text) in FRAME {
        let got = match gattrs.get(k) {
            Some(a) => attr_first(a)?,
            None => f64::NAN,
        };
        // 파이썬 `not abs(got - want) < 1e-6` — nan 도 틀이 바뀐 것
        let close = (got - want).abs() < 1e-6;
        if !close {
            return Err(Bad::Kma(format!(
                "격자 틀이 바뀌었다({k}={}, 실측 {want_text}) — 그리지 않는다",
                crate::py::float_repr(got)
            )));
        }
    }
    let Some(daddr) = h.link(&root, "data")? else {
        return no("data 가 없다(h5py KeyError)");
    };
    let msgs = h.header(daddr)?;
    let one = |t: u8| -> R<Option<&Msg<'_>>> {
        let mut it = msgs.iter().filter(|m| m.typ == t);
        let m = it.next();
        if it.next().is_some() {
            return no("같은 메시지가 둘");
        }
        Ok(m)
    };
    let Some(ds) = one(0x01)? else {
        return no("data 가 데이터셋이 아니다");
    };
    let Some(dims) = dataspace(ds.data)? else {
        return no("data 의 공간이 null");
    };
    if dims != [N as u64, N as u64] {
        let parts: Vec<String> = dims.iter().map(u64::to_string).collect();
        let shape = match parts.len() {
            1 => format!("({},)", parts[0]),
            _ => format!("({})", parts.join(", ")),
        };
        return Err(Bad::Kma(format!(
            "격자 크기가 {shape} — 2049×2049 여야 한다"
        )));
    }
    let Some(dt) = one(0x03)? else {
        return no("data 의 형이 없다");
    };
    let Some(t) = datatype(dt.data)? else {
        return no("data 가 정수 · IEEE 실수가 아니다");
    };
    let el = t.size();
    let Some(layout) = one(0x08)? else {
        return no("data 의 배치가 없다");
    };
    let mut c = Cur::new(layout.data);
    if c.u8()? != 3 || c.u8()? != 2 {
        return no("data 배치가 chunked(layout v3)가 아니다");
    }
    if c.u8()? != 3 {
        return no("chunk 차원 수");
    }
    let bt = c.u64()?;
    let cd = [c.u32()? as usize, c.u32()? as usize];
    if c.u32()? as usize != el || cd.iter().any(|&d| d == 0 || d > N) {
        return no("chunk 크기");
    }
    let pipe = match one(0x0b)? {
        Some(m) => filters(m.data, el)?,
        None => Vec::new(),
    };
    let fill = match one(0x05)? {
        Some(m) => fill_value(m.data, el)?,
        None => None,
    };
    let scale = {
        let a = h.attrs(&msgs)?;
        match a.get("data_scale") {
            Some(a) => attr_first(a)?,
            None => 1.0,
        }
    };

    // chunk 들 — B-tree v1(종류 1)
    let mut chunks: BTreeMap<(usize, usize), (u64, usize)> = BTreeMap::new();
    let mut stack = vec![(bt, None::<u8>)];
    let mut nodes = 0;
    while let Some((addr, want_level)) = stack.pop() {
        nodes += 1;
        if nodes > 10_000 {
            return no("chunk B-tree 가 너무 크다");
        }
        let head = h.at(addr, 24)?;
        let mut c = Cur::new(head);
        if c.take(4)? != b"TREE" || c.u8()? != 1 {
            return no("chunk B-tree 마디");
        }
        let level = c.u8()?;
        if want_level.is_some_and(|w| w != level) {
            return no("chunk B-tree 깊이");
        }
        let n = usize::from(c.u16()?);
        let key = 8 + 8 * 3;
        let node = h.at(addr, 24 + n * (key + 8) + key)?;
        let mut c = Cur::new(&node[24..]);
        for _ in 0..n {
            let size = c.u32()? as usize;
            let mask = c.u32()?;
            let off = [c.u64()?, c.u64()?, c.u64()?];
            let child = c.u64()?;
            if level > 0 {
                stack.push((child, Some(level - 1)));
                continue;
            }
            if mask != 0 {
                return no("조각마다 필터를 건너뛴 표지");
            }
            let (r, q) = (off[0] as usize, off[1] as usize);
            if off[2] != 0 || r % cd[0] != 0 || q % cd[1] != 0 || r >= N || q >= N {
                return no("chunk 자리");
            }
            if chunks.insert((r, q), (child, size)).is_some() {
                return no("같은 자리의 chunk 가 둘");
            }
        }
    }

    let fill_v = fill.as_ref().map(|f| t.get(f));
    let mut out = vec![f64::NAN; N * N];
    let put = |v: f64| if v <= -9000.0 { f64::NAN } else { v / scale };
    let csize = cd[0] * cd[1] * el;
    for r0 in (0..N).step_by(cd[0]) {
        for q0 in (0..N).step_by(cd[1]) {
            let raw = match chunks.get(&(r0, q0)) {
                Some(&(addr, size)) => {
                    let mut b = h.at(addr, size)?.to_vec();
                    for f in pipe.iter().rev() {
                        b = match f {
                            1 => inflate(&b, csize)?,
                            _ => unshuffle(&b, el),
                        };
                    }
                    if b.len() != csize {
                        return no("chunk 크기가 맞지 않는다");
                    }
                    Some(b)
                }
                None => None,
            };
            if raw.is_none() && fill_v.is_none() {
                return no("빈 chunk 인데 채움 값이 정해지지 않았다");
            }
            for i in 0..cd[0].min(N - r0) {
                for j in 0..cd[1].min(N - q0) {
                    let v = match &raw {
                        Some(b) => t.get(&b[(i * cd[1] + j) * el..]),
                        None => fill_v.expect("위에서 걸렀다"),
                    };
                    out[(r0 + i) * N + q0 + j] = put(v);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup3_known_values() {
        // Bob Jenkins lookup3.c 의 driver5 값(hashlittle, 초깃값 0)
        assert_eq!(lookup3(b""), 0xdead_beef);
        assert_eq!(lookup3(b"Four score and seven years ago"), 0x1777_0551);
    }

    #[test]
    fn refuses_what_it_does_not_know() {
        assert_eq!(
            parse_nc(b"\x89HDF\r\n\x1a\n"),
            Err(Bad::Unsupported("HDF5 구조가 잘렸다"))
        );
        let mut sb = b"\x89HDF\r\n\x1a\n".to_vec();
        sb.extend([2, 8, 8, 0]);
        sb.resize(100, 0);
        assert!(matches!(parse_nc(&sb), Err(Bad::Unsupported(_))));
    }

    /// `GN_NC_CHECK=<폴더>` — 폴더의 `*.nc` 를 읽어 같은 이름 `.f8`(파이썬 판 parse_nc 결과, f8 LE) 또는
    /// `.err`(파이썬 판 KmaError 글) · `.unsup`(h5py 가 다르게 하거나 멈추는 것)과 견준다. 실제 기상청 표본은 저장소에 두지 않는다.
    #[test]
    fn matches_h5py_files() {
        let Some(dir) = std::env::var_os("GN_NC_CHECK") else {
            return;
        };
        let mut n = 0;
        for e in std::fs::read_dir(&dir).expect("폴더") {
            let p = e.expect("항목").path();
            if p.extension().is_none_or(|x| x != "nc") {
                continue;
            }
            let got = parse_nc(&std::fs::read(&p).expect("파일"));
            let f8 = p.with_extension("f8");
            let err = p.with_extension("err");
            if f8.exists() {
                let want = std::fs::read(&f8).expect("f8");
                let got = got.unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
                assert_eq!(want.len(), got.len() * 8, "{}", p.display());
                for (i, (w, g)) in want.chunks(8).zip(&got).enumerate() {
                    let w = f64::from_le_bytes(w.try_into().expect("8"));
                    assert!(
                        w.to_bits() == g.to_bits() || (w.is_nan() && g.is_nan()),
                        "{} 칸 {i}: {w} ≠ {g}",
                        p.display()
                    );
                }
            } else if err.exists() {
                let want = std::fs::read_to_string(&err).expect("err");
                assert_eq!(got, Err(Bad::Kma(want)), "{}", p.display());
            } else {
                assert!(
                    matches!(got, Err(Bad::Unsupported(_))),
                    "{}: {got:?}",
                    p.display()
                );
            }
            n += 1;
        }
        eprintln!("GN_NC_CHECK: {n}개 같음");
        // 깨진 파일에 멈추지(panic) 않는지 — 메타데이터 자리(앞 · 뒤)의 바이트를 바꾸고 잘라 본다
        let base = std::path::Path::new(&dir).join("rain1.nc");
        if let Ok(b) = std::fs::read(&base) {
            let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
            for i in 0..300 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let mut m = b.clone();
                let span = 4096.min(m.len());
                let at = if i % 2 == 0 {
                    (x as usize) % span
                } else {
                    m.len() - 1 - (x as usize) % span
                };
                m[at] ^= (x >> 32) as u8 | 1;
                let _ = parse_nc(&m);
                let _ = parse_nc(&b[..(x as usize >> 8) % b.len()]);
            }
        }
        assert!(n > 0);
    }
}
