#![allow(non_snake_case, non_camel_case_types, static_mut_refs)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

// ============================================================================
// Minimal Win32 FFI (zero external crate dependencies)
// ============================================================================
type HMODULE = *mut c_void;
type HANDLE = *mut c_void;
type BOOL = i32;
type DWORD = u32;
type LPCWSTR = *const u16;
type LPCSTR = *const c_char;

const DLL_PROCESS_ATTACH: DWORD = 1;
const PAGE_EXECUTE_READWRITE: DWORD = 0x40;
const MEM_COMMIT: DWORD = 0x1000;
const MEM_RESERVE: DWORD = 0x2000;
const IMAGE_DIRECTORY_ENTRY_IMPORT: usize = 1;

extern "system" {
    fn GetModuleHandleW(lpModuleName: LPCWSTR) -> HMODULE;
    fn GetModuleFileNameW(hModule: HMODULE, lpFilename: *mut u16, nSize: DWORD) -> DWORD;
    fn GetSystemDirectoryW(lpBuffer: *mut u16, uSize: DWORD) -> DWORD;
    fn LoadLibraryW(lpLibFileName: LPCWSTR) -> HMODULE;
    fn GetProcAddress(hModule: HMODULE, lpProcName: LPCSTR) -> *mut c_void;
    fn VirtualProtect(
        lpAddress: *mut c_void,
        dwSize: usize,
        flNewProtect: DWORD,
        lpflOldProtect: *mut DWORD,
    ) -> BOOL;
    fn VirtualAlloc(
        lpAddress: *mut c_void,
        dwSize: usize,
        flAllocationType: DWORD,
        flProtect: DWORD,
    ) -> *mut c_void;
    fn FlushInstructionCache(hProcess: HANDLE, lpBaseAddress: *const c_void, dwSize: usize) -> BOOL;
    fn GetCurrentProcess() -> HANDLE;
}

// ============================================================================
// version.dll Proxy (lazily forwards all 17 System32\version.dll exports)
// ============================================================================
static REAL_VERSION_DLL: AtomicUsize = AtomicUsize::new(0);

unsafe fn load_real_proc(name_nul: &[u8]) -> usize {
    let mut h = REAL_VERSION_DLL.load(Ordering::Acquire) as HMODULE;
    if h.is_null() {
        let mut sysdir = [0u16; 260];
        let len = GetSystemDirectoryW(sysdir.as_mut_ptr(), sysdir.len() as u32) as usize;
        let suffix: Vec<u16> = "\\version.dll\0".encode_utf16().collect();
        if len == 0 || len + suffix.len() >= sysdir.len() {
            return 0;
        }
        sysdir[len..len + suffix.len()].copy_from_slice(&suffix);
        h = LoadLibraryW(sysdir.as_ptr());
        if h.is_null() {
            return 0;
        }
        REAL_VERSION_DLL.store(h as usize, Ordering::Release);
    }
    GetProcAddress(h, name_nul.as_ptr() as LPCSTR) as usize
}

macro_rules! declare_version_exports {
    ($($name:ident, $init:ident, $slot:ident);* $(;)?) => {
        $(
            #[no_mangle]
            static mut $slot: usize = 0;

            #[no_mangle]
            unsafe extern "C" fn $init() -> usize {
                let p = $slot;
                if p != 0 { return p; }
                let r = load_real_proc(concat!(stringify!($name), "\0").as_bytes());
                $slot = r;
                r
            }

            core::arch::global_asm!(
                concat!(
                    ".globl ", stringify!($name), "\n",
                    stringify!($name), ":\n",
                    "    mov rax, qword ptr [rip + ", stringify!($slot), "]\n",
                    "    test rax, rax\n",
                    "    jnz 2f\n",
                    "    push rcx\n",
                    "    push rdx\n",
                    "    push r8\n",
                    "    push r9\n",
                    "    sub rsp, 40\n",
                    "    call ", stringify!($init), "\n",
                    "    add rsp, 40\n",
                    "    pop r9\n",
                    "    pop r8\n",
                    "    pop rdx\n",
                    "    pop rcx\n",
                    "2:\n",
                    "    jmp rax\n",
                )
            );
        )*
    };
}

declare_version_exports! {
    GetFileVersionInfoA, init_GetFileVersionInfoA, SLOT_GetFileVersionInfoA;
    GetFileVersionInfoByHandle, init_GetFileVersionInfoByHandle, SLOT_GetFileVersionInfoByHandle;
    GetFileVersionInfoExA, init_GetFileVersionInfoExA, SLOT_GetFileVersionInfoExA;
    GetFileVersionInfoExW, init_GetFileVersionInfoExW, SLOT_GetFileVersionInfoExW;
    GetFileVersionInfoSizeA, init_GetFileVersionInfoSizeA, SLOT_GetFileVersionInfoSizeA;
    GetFileVersionInfoSizeExA, init_GetFileVersionInfoSizeExA, SLOT_GetFileVersionInfoSizeExA;
    GetFileVersionInfoSizeExW, init_GetFileVersionInfoSizeExW, SLOT_GetFileVersionInfoSizeExW;
    GetFileVersionInfoSizeW, init_GetFileVersionInfoSizeW, SLOT_GetFileVersionInfoSizeW;
    GetFileVersionInfoW, init_GetFileVersionInfoW, SLOT_GetFileVersionInfoW;
    VerFindFileA, init_VerFindFileA, SLOT_VerFindFileA;
    VerFindFileW, init_VerFindFileW, SLOT_VerFindFileW;
    VerInstallFileA, init_VerInstallFileA, SLOT_VerInstallFileA;
    VerInstallFileW, init_VerInstallFileW, SLOT_VerInstallFileW;
    VerLanguageNameA, init_VerLanguageNameA, SLOT_VerLanguageNameA;
    VerLanguageNameW, init_VerLanguageNameW, SLOT_VerLanguageNameW;
    VerQueryValueA, init_VerQueryValueA, SLOT_VerQueryValueA;
    VerQueryValueW, init_VerQueryValueW, SLOT_VerQueryValueW;
}

// ============================================================================
// Minimal UTF-8 JSON parser (supports strings, escapes, \uXXXX + surrogates)
// ============================================================================
struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        let b = s.as_bytes();
        let pos = if b.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
        Self { bytes: b, pos }
    }
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                _ => break,
            }
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }
    fn expect(&mut self, ch: u8) -> Option<()> {
        if self.peek() == Some(ch) {
            self.pos += 1;
            Some(())
        } else {
            None
        }
    }
    fn parse_hex4(&mut self) -> Option<u16> {
        if self.pos + 4 > self.bytes.len() { return None; }
        let s = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).ok()?;
        self.pos += 4;
        u16::from_str_radix(s, 16).ok()
    }
    fn parse_string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return String::from_utf8(out).ok();
            } else if b == b'\\' {
                if self.pos >= self.bytes.len() { return None; }
                let e = self.bytes[self.pos];
                self.pos += 1;
                match e {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0C),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let c1 = self.parse_hex4()?;
                        let ch = if (0xD800..=0xDBFF).contains(&c1) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") { return None; }
                            self.pos += 2;
                            let c2 = self.parse_hex4()?;
                            let cp = 0x10000 + (((c1 - 0xD800) as u32) << 10) + ((c2 - 0xDC00) as u32);
                            char::from_u32(cp)?
                        } else {
                            char::from_u32(c1 as u32)?
                        };
                        let mut tmp = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                    }
                    _ => return None,
                }
            } else {
                out.push(b);
            }
        }
        None
    }
    fn parse_string_map(&mut self) -> Option<Vec<(String, String)>> {
        self.expect(b'{')?;
        let mut out = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(out);
        }
        loop {
            let k = self.parse_string()?;
            self.expect(b':')?;
            let v = self.parse_string()?;
            out.push((k, v));
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => { self.pos += 1; break; }
                _ => return None,
            }
        }
        Some(out)
    }
    fn skip_value(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => { self.parse_string()?; }
            b'{' => {
                self.pos += 1;
                if self.peek() == Some(b'}') { self.pos += 1; return Some(()); }
                loop {
                    self.parse_string()?;
                    self.expect(b':')?;
                    self.skip_value()?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b'}' => { self.pos += 1; break; }
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.pos += 1;
                if self.peek() == Some(b']') { self.pos += 1; return Some(()); }
                loop {
                    self.skip_value()?;
                    match self.peek()? {
                        b',' => self.pos += 1,
                        b']' => { self.pos += 1; break; }
                        _ => return None,
                    }
                }
            }
            _ => {
                while self.pos < self.bytes.len() {
                    match self.bytes[self.pos] {
                        b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n' => break,
                        _ => self.pos += 1,
                    }
                }
            }
        }
        Some(())
    }
}

// ============================================================================
// Translation engine: exact + normalized newlines + multi-slot {} templates
// ============================================================================
struct Template {
    literals: Vec<String>,   // len = slots + 1
    zh_literals: Vec<String>, // len = slots + 1
    specificity: usize,
}

impl Template {
    fn parse(key: &str, val: &str) -> Option<Self> {
        let kn = normalize_nl(key);
        let vn = normalize_nl(val);
        let literals: Vec<String> = kn.split("{}").map(|s| s.to_string()).collect();
        let zh_literals: Vec<String> = vn.split("{}").map(|s| s.to_string()).collect();
        if literals.len() < 2 || literals.len() != zh_literals.len() {
            return None;
        }
        let specificity: usize = literals.iter().map(|s| s.len()).sum();
        Some(Self { literals, zh_literals, specificity })
    }

    fn match_str<'a>(&self, input: &'a str) -> Option<Vec<&'a str>> {
        let first = &self.literals[0];
        if !input.starts_with(first.as_str()) {
            return None;
        }
        let mut rest = &input[first.len()..];
        let num_slots = self.literals.len() - 1;
        let mut caps = Vec::with_capacity(num_slots);

        for i in 1..self.literals.len() {
            let lit = &self.literals[i];
            let is_last = i == num_slots;
            if is_last {
                if lit.is_empty() {
                    caps.push(rest);
                    return Some(caps);
                }
                if let Some(mid) = rest.strip_suffix(lit.as_str()) {
                    caps.push(mid);
                    return Some(caps);
                }
                return None;
            } else {
                let idx = rest.find(lit.as_str())?;
                caps.push(&rest[..idx]);
                rest = &rest[idx + lit.len()..];
            }
        }
        None
    }
}

fn normalize_nl(s: &str) -> String {
    if !s.contains('\r') && !s.contains('#') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn to_gm_nl(s: &str) -> String {
    if !s.contains('\n') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut prev_cr = false;
    for ch in s.chars() {
        if ch == '\n' && !prev_cr {
            out.push('\r');
        }
        out.push(ch);
        prev_cr = ch == '\r';
    }
    out
}

struct TranslationTable {
    exact: HashMap<String, String>,
    exact_hash_nl: HashMap<String, String>, // keys with # normalized to \n
    templates: Vec<Template>,
    log_untranslated: bool,
    log_path: PathBuf,
    seen_untranslated: Mutex<HashSet<String>>,
}

impl TranslationTable {
    fn load(zh_dir: &Path) -> Self {
        let mut exact = HashMap::new();
        let mut exact_hash_nl = HashMap::new();
        let mut templates = Vec::new();
        let json_path = zh_dir.join("zh-CN.json");
        if let Ok(content) = fs::read_to_string(&json_path) {
            let mut p = JsonParser::new(&content);
            if p.expect(b'{').is_some() && p.peek() != Some(b'}') {
                loop {
                    let Some(section) = p.parse_string() else { break; };
                    if p.expect(b':').is_none() { break; }
                    if section == "exact" {
                        if let Some(entries) = p.parse_string_map() {
                            for (k, v) in entries {
                                let kn = normalize_nl(&k);
                                let vn = normalize_nl(&v);
                                if kn.contains('#') {
                                    exact_hash_nl.insert(kn.replace('#', "\n"), vn.replace('#', "\n"));
                                }
                                exact.insert(kn, vn.replace('#', "\n"));
                            }
                        }
                    } else if section == "prefix" {
                        if let Some(entries) = p.parse_string_map() {
                            for (k, v) in entries {
                                let tk = format!("{}{{}}", k);
                                let tv = format!("{}{{}}", v);
                                if let Some(t) = Template::parse(&tk, &tv) {
                                    templates.push(t);
                                }
                            }
                        }
                    } else if section == "templates" {
                        if let Some(entries) = p.parse_string_map() {
                            for (k, v) in entries {
                                if let Some(t) = Template::parse(&k, &v) {
                                    templates.push(t);
                                }
                            }
                        }
                    } else {
                        let _ = p.skip_value();
                    }
                    match p.peek() {
                        Some(b',') => p.pos += 1,
                        Some(b'}') => break,
                        _ => break,
                    }
                }
            }
        }
        // More specific literal templates win first
        templates.sort_by(|a, b| b.specificity.cmp(&a.specificity));
        let log_untranslated = zh_dir.join("debug.flag").exists();
        Self {
            exact,
            exact_hash_nl,
            templates,
            log_untranslated,
            log_path: zh_dir.join("untranslated.log"),
            seen_untranslated: Mutex::new(HashSet::new()),
        }
    }

    fn lookup_exact_or_singular(&self, s: &str) -> Option<&str> {
        if let Some(v) = self.exact.get(s) {
            return Some(v.as_str());
        }
        if let Some(v) = self.exact_hash_nl.get(s) {
            return Some(v.as_str());
        }
        let trimmed = s.trim();
        if trimmed.len() != s.len() && !trimmed.is_empty() {
            if let Some(v) = self.exact.get(trimmed) {
                return Some(v.as_str());
            }
        }
        // Simple English plural fallback (e.g. "Rockets" -> "Rocket", "Bombs" -> "Bomb")
        if let Some(sing) = s.strip_suffix('s') {
            if let Some(v) = self.exact.get(sing) {
                return Some(v.as_str());
            }
        }
        None
    }

    fn translate_inner(&self, input: &str, depth: usize) -> Option<String> {
        if input.is_empty() || depth > 3 {
            return None;
        }
        if let Some(v) = self.lookup_exact_or_singular(input) {
            return Some(v.to_string());
        }
        // Handle multi-line composite blocks (e.g., boat value breakdown or tooltips)
        if input.contains('\n') && depth == 0 {
            let mut changed = false;
            let mut lines_out = Vec::new();
            for line in input.split('\n') {
                if let Some(zh_line) = self.translate_inner(line, depth + 1) {
                    changed = true;
                    lines_out.push(zh_line);
                } else {
                    lines_out.push(line.to_string());
                }
            }
            if changed {
                return Some(lines_out.join("\n"));
            }
        }
        for tpl in &self.templates {
            if let Some(caps) = tpl.match_str(input) {
                let mut out = String::new();
                for i in 0..caps.len() {
                    out.push_str(&tpl.zh_literals[i]);
                    let cap = caps[i];
                    if !cap.is_empty() && cap.bytes().any(|b| b.is_ascii_alphabetic()) {
                        if let Some(zh_cap) = self.translate_inner(cap, depth + 1) {
                            out.push_str(&zh_cap);
                        } else {
                            out.push_str(cap);
                        }
                    } else {
                        out.push_str(cap);
                    }
                }
                out.push_str(&tpl.zh_literals[caps.len()]);
                return Some(out);
            }
        }
        None
    }

    fn translate(&self, raw_input: &str) -> Option<String> {
        if raw_input.is_empty() {
            return None;
        }
        let norm = normalize_nl(raw_input);
        if let Some(zh) = self.translate_inner(&norm, 0) {
            return Some(to_gm_nl(&zh));
        }
        // Record untranslated strings containing ASCII letters when debug.flag is present
        if self.log_untranslated && raw_input.bytes().any(|b| b.is_ascii_alphabetic()) {
            if let Ok(mut seen) = self.seen_untranslated.lock() {
                if seen.insert(raw_input.to_string()) {
                    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.log_path) {
                        let escaped = raw_input
                            .replace('\\', "\\\\")
                            .replace('\r', "\\r")
                            .replace('\n', "\\n");
                        let _ = writeln!(f, "{}", escaped);
                    }
                }
            }
        }
        None
    }
}

static TRANSLATIONS: OnceLock<TranslationTable> = OnceLock::new();
static PATCHED_DATAWIN: OnceLock<Vec<u16>> = OnceLock::new();
static ORIG_CREATE_FILE_W: AtomicUsize = AtomicUsize::new(0);
static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static HOOKS_INSTALLED: AtomicBool = AtomicBool::new(false);

fn write_log(msg: &str) {
    if let Some(p) = LOG_PATH.get() {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{}", msg);
        }
    }
}

// Ring buffer per thread so original draw calls never observe freed pointers
const RING_SLOTS: usize = 32;
thread_local! {
    static STR_RING: RefCell<(usize, Vec<Option<CString>>)> = RefCell::new((0, vec![None; RING_SLOTS]));
}

type FnOrigWidth = unsafe extern "C" fn(*const c_char, i32, i32) -> i32;

fn is_no_line_start(ch: char) -> bool {
    matches!(
        ch,
        '，' | '。' | '！' | '？' | '；' | '：' | '、' | '）' | '】' | '》' | '”' | '’'
            | ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']'
    )
}

unsafe fn wrap_text_to_width(text: &str, max_w: i32) -> Option<String> {
    if max_w <= 20 || !text.bytes().any(|b| b >= 0x80) {
        return None;
    }
    let width_ptr = ORIG_WIDTH;
    if width_ptr == 0 {
        return None;
    }
    let orig_width: FnOrigWidth = std::mem::transmute(width_ptr);

    let mut changed = false;
    let mut out_lines = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            out_lines.push(String::new());
            continue;
        }
        if let Ok(cs) = CString::new(line) {
            if orig_width(cs.as_ptr(), -1, -1) <= max_w {
                out_lines.push(line.to_string());
                continue;
            }
        }
        // Greedy line wrap using GameMaker's own ORIG_WIDTH measurement
        let mut cur = String::new();
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let ch = chars[i];
            cur.push(ch);
            // Peek ahead: avoid leaving forbidden punctuation alone on next line
            let width_px = if let Ok(cs) = CString::new(cur.as_str()) {
                orig_width(cs.as_ptr(), -1, -1)
            } else {
                0
            };
            if width_px > max_w && cur.chars().count() > 1 {
                cur.pop();
                if is_no_line_start(ch) {
                    // Keep closing punctuation attached to current line
                    cur.push(ch);
                    out_lines.push(cur);
                    cur = String::new();
                    changed = true;
                    i += 1;
                    continue;
                }
                // Prefer breaking after ASCII space if near end of line
                out_lines.push(cur.trim_end().to_string());
                cur = String::new();
                changed = true;
                if ch != ' ' {
                    cur.push(ch);
                }
            }
            i += 1;
        }
        if !cur.is_empty() {
            out_lines.push(cur);
        }
    }
    if changed {
        Some(out_lines.join("\r\n"))
    } else {
        None
    }
}

fn push_ring_str(zh: String) -> Option<*const c_char> {
    let cs = CString::new(zh).ok()?;
    Some(STR_RING.with(|cell| {
        let mut guard = cell.borrow_mut();
        let idx = guard.0 % RING_SLOTS;
        guard.0 = guard.0.wrapping_add(1);
        guard.1[idx] = Some(cs);
        guard.1[idx].as_ref().unwrap().as_ptr()
    }))
}

#[no_mangle]
extern "C" fn translate_text(src: *const c_char) -> *const c_char {
    if src.is_null() {
        return src;
    }
    let res = catch_unwind(AssertUnwindSafe(|| unsafe {
        let Some(table) = TRANSLATIONS.get() else {
            return src;
        };
        let Ok(s) = CStr::from_ptr(src).to_str() else {
            return src;
        };
        let Some(zh) = table.translate(s) else {
            return src;
        };
        push_ring_str(zh).unwrap_or(src)
    }));
    res.unwrap_or(src)
}

#[no_mangle]
extern "C" fn translate_text_ext(src: *const c_char, max_w: i32) -> *const c_char {
    if src.is_null() {
        return src;
    }
    let res = catch_unwind(AssertUnwindSafe(|| unsafe {
        let Some(table) = TRANSLATIONS.get() else {
            return src;
        };
        let Ok(s) = CStr::from_ptr(src).to_str() else {
            return src;
        };
        if let Some(zh) = table.translate(s) {
            let final_zh = if max_w > 0 {
                wrap_text_to_width(&zh, max_w).unwrap_or(zh)
            } else {
                zh
            };
            return push_ring_str(final_zh).unwrap_or(src);
        }
        // If already CJK (e.g., passed back through recursive calls), still wrap if requested
        if max_w > 0 {
            if let Some(wrapped) = wrap_text_to_width(s, max_w) {
                return push_ring_str(wrapped).unwrap_or(src);
            }
        }
        src
    }));
    res.unwrap_or(src)
}

// ============================================================================
// x64 Inline Hooks for all 6 GameMaker GR_Text_* entry points
// (All 6 share the exact same 15-byte position-independent prologue!)
// ============================================================================
const EXPECTED_PROLOGUE: [u8; 15] = [
    0x48, 0x8B, 0xC4,       // mov rax, rsp
    0x48, 0x89, 0x58, 0x08, // mov [rax+8], rbx
    0x48, 0x89, 0x68, 0x10, // mov [rax+10], rbp
    0x48, 0x89, 0x70, 0x18, // mov [rax+18], rsi
];

// Supported build: Cat Goes Fishing Steam Build 15262279 (Aug 2024 60 FPS YYC x64)
const RVA_GR_TEXT_DRAW: usize = 0xA17940;
const RVA_GR_TEXT_DRAW_COLOR: usize = 0xA17BB0;
const RVA_GR_TEXT_DRAW_TRANS: usize = 0xA17E20;
const RVA_GR_TEXT_DRAW_EXT_TRANS_COLOR: usize = 0xA18210;
const RVA_GR_TEXT_HEIGHT: usize = 0xA18640;
const RVA_GR_TEXT_WIDTH: usize = 0xA18810;

// GR_Text_Draw*(xmm0=x, xmm1=y, r8=str, r9d=sep, [entry_rsp+0x28]=w, ...)
// After 8 pushes (64) + sub rsp, 136 (136) = 200 bytes delta:
//   saved r8  = [rsp + 160]
//   orig w    = [rsp + 200 + 0x28] = [rsp + 240]
// Entry RSP % 16 == 8; after -200, RSP % 16 == 0 (Win64 ABI aligned for call!)
macro_rules! define_r8_hook {
    ($stub:ident, $orig:ident) => {
        #[no_mangle]
        static mut $orig: usize = 0;

        core::arch::global_asm!(
            concat!(
                ".globl ", stringify!($stub), "\n",
                stringify!($stub), ":\n",
                "    pushfq\n",
                "    push rax\n",
                "    push rcx\n",
                "    push rdx\n",
                "    push r8\n",
                "    push r9\n",
                "    push r10\n",
                "    push r11\n",
                "    sub rsp, 136\n",
                "    movdqu [rsp+32], xmm0\n",
                "    movdqu [rsp+48], xmm1\n",
                "    movdqu [rsp+64], xmm2\n",
                "    movdqu [rsp+80], xmm3\n",
                "    movdqu [rsp+96], xmm4\n",
                "    movdqu [rsp+112], xmm5\n",
                "    mov rcx, r8\n",
                "    mov edx, dword ptr [rsp+240]\n",
                "    call translate_text_ext\n",
                "    mov [rsp+160], rax\n",
                "    movdqu xmm0, [rsp+32]\n",
                "    movdqu xmm1, [rsp+48]\n",
                "    movdqu xmm2, [rsp+64]\n",
                "    movdqu xmm3, [rsp+80]\n",
                "    movdqu xmm4, [rsp+96]\n",
                "    movdqu xmm5, [rsp+112]\n",
                "    add rsp, 136\n",
                "    pop r11\n",
                "    pop r10\n",
                "    pop r9\n",
                "    pop r8\n",
                "    pop rdx\n",
                "    pop rcx\n",
                "    pop rax\n",
                "    popfq\n",
                "    jmp qword ptr [rip + ", stringify!($orig), "]\n",
            )
        );
        extern "C" { fn $stub(); }
    };
}

// GR_Text_Height/Width(rcx=str, edx=sep, r8d=w)
// saved rcx = [rsp + 176]
macro_rules! define_rcx_hook {
    ($stub:ident, $orig:ident) => {
        #[no_mangle]
        static mut $orig: usize = 0;

        core::arch::global_asm!(
            concat!(
                ".globl ", stringify!($stub), "\n",
                stringify!($stub), ":\n",
                "    pushfq\n",
                "    push rax\n",
                "    push rcx\n",
                "    push rdx\n",
                "    push r8\n",
                "    push r9\n",
                "    push r10\n",
                "    push r11\n",
                "    sub rsp, 136\n",
                "    movdqu [rsp+32], xmm0\n",
                "    movdqu [rsp+48], xmm1\n",
                "    movdqu [rsp+64], xmm2\n",
                "    movdqu [rsp+80], xmm3\n",
                "    movdqu [rsp+96], xmm4\n",
                "    movdqu [rsp+112], xmm5\n",
                "    mov edx, r8d\n",
                "    call translate_text_ext\n",
                "    mov [rsp+176], rax\n",
                "    movdqu xmm0, [rsp+32]\n",
                "    movdqu xmm1, [rsp+48]\n",
                "    movdqu xmm2, [rsp+64]\n",
                "    movdqu xmm3, [rsp+80]\n",
                "    movdqu xmm4, [rsp+96]\n",
                "    movdqu xmm5, [rsp+112]\n",
                "    add rsp, 136\n",
                "    pop r11\n",
                "    pop r10\n",
                "    pop r9\n",
                "    pop r8\n",
                "    pop rdx\n",
                "    pop rcx\n",
                "    pop rax\n",
                "    popfq\n",
                "    jmp qword ptr [rip + ", stringify!($orig), "]\n",
            )
        );
        extern "C" { fn $stub(); }
    };
}

define_r8_hook!(hook_draw, ORIG_DRAW);
define_r8_hook!(hook_draw_color, ORIG_DRAW_COLOR);
define_r8_hook!(hook_draw_trans, ORIG_DRAW_TRANS);
define_r8_hook!(hook_draw_ext_trans_color, ORIG_DRAW_EXT_TRANS_COLOR);
define_rcx_hook!(hook_height, ORIG_HEIGHT);
define_rcx_hook!(hook_width, ORIG_WIDTH);

unsafe fn write_abs_jmp(dst: *mut u8, target: usize) {
    let mut patch = [0u8; 14];
    patch[0] = 0xFF;
    patch[1] = 0x25;
    patch[6..14].copy_from_slice(&(target as u64).to_le_bytes());
    std::ptr::copy_nonoverlapping(patch.as_ptr(), dst, 14);
}

unsafe fn install_inline_hook(target_addr: usize, stub_addr: usize, orig_slot: *mut usize) -> bool {
    let target = target_addr as *mut u8;
    let cur = std::slice::from_raw_parts(target, EXPECTED_PROLOGUE.len());
    if cur != EXPECTED_PROLOGUE {
        return false;
    }
    let tramp = VirtualAlloc(std::ptr::null_mut(), 64, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as *mut u8;
    if tramp.is_null() {
        return false;
    }
    std::ptr::copy_nonoverlapping(target, tramp, 15);
    write_abs_jmp(tramp.add(15), target_addr + 15);
    *orig_slot = tramp as usize;

    let mut old_prot: DWORD = 0;
    if VirtualProtect(target as *mut c_void, 16, PAGE_EXECUTE_READWRITE, &mut old_prot) == 0 {
        return false;
    }
    write_abs_jmp(target, stub_addr);
    *target.add(14) = 0x90;
    let _ = VirtualProtect(target as *mut c_void, 16, old_prot, &mut old_prot);
    let _ = FlushInstructionCache(GetCurrentProcess(), target as *const c_void, 16);
    true
}

// ============================================================================
// IAT Hook on CreateFileW to transparently redirect data.win -> zhCN\data.win
// ============================================================================
type FnCreateFileW = unsafe extern "system" fn(
    LPCWSTR, DWORD, DWORD, *mut c_void, DWORD, DWORD, HANDLE
) -> HANDLE;

unsafe extern "system" fn hooked_create_file_w(
    lpFileName: LPCWSTR,
    dwDesiredAccess: DWORD,
    dwShareMode: DWORD,
    lpSecurityAttributes: *mut c_void,
    dwCreationDisposition: DWORD,
    dwFlagsAndAttributes: DWORD,
    hTemplateFile: HANDLE,
) -> HANDLE {
    let orig: FnCreateFileW = std::mem::transmute(ORIG_CREATE_FILE_W.load(Ordering::Acquire));
    if !lpFileName.is_null() {
        if let Some(patched) = PATCHED_DATAWIN.get() {
            let mut len = 0usize;
            while *lpFileName.add(len) != 0 && len < 1024 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(lpFileName, len);
            let s = String::from_utf16_lossy(slice);
            let low = s.to_ascii_lowercase();
            if low == "data.win" || low.ends_with("\\data.win") || low.ends_with("/data.win") {
                write_log(&format!("Redirecting {} -> zhCN\\data.win", s));
                return orig(
                    patched.as_ptr(),
                    dwDesiredAccess,
                    dwShareMode,
                    lpSecurityAttributes,
                    dwCreationDisposition,
                    dwFlagsAndAttributes,
                    hTemplateFile,
                );
            }
        }
    }
    orig(
        lpFileName,
        dwDesiredAccess,
        dwShareMode,
        lpSecurityAttributes,
        dwCreationDisposition,
        dwFlagsAndAttributes,
        hTemplateFile,
    )
}

unsafe fn install_iat_hook_create_file_w(base: usize) -> bool {
    if *(base as *const u16) != 0x5A4D { return false; }
    let e_lfanew = *((base + 0x3C) as *const u32) as usize;
    let nt = base + e_lfanew;
    if *(nt as *const u32) != 0x00004550 { return false; }
    let opt = nt + 24;
    let imp_rva = *((opt + 112 + IMAGE_DIRECTORY_ENTRY_IMPORT * 8) as *const u32) as usize;
    if imp_rva == 0 { return false; }

    let mut desc = base + imp_rva;
    loop {
        let oft = *(desc as *const u32) as usize;
        let name_rva = *((desc + 12) as *const u32) as usize;
        let ft = *((desc + 16) as *const u32) as usize;
        if name_rva == 0 { break; }
        let dll_name = CStr::from_ptr((base + name_rva) as *const c_char).to_string_lossy().to_ascii_lowercase();
        if dll_name == "kernel32.dll" {
            let mut oft_p = (base + if oft != 0 { oft } else { ft }) as *const u64;
            let mut ft_p = (base + ft) as *mut usize;
            while *oft_p != 0 {
                if (*oft_p & (1u64 << 63)) == 0 {
                    let imp_by_name = (base + (*oft_p as usize) + 2) as *const c_char;
                    if let Ok(fn_name) = CStr::from_ptr(imp_by_name).to_str() {
                        if fn_name == "CreateFileW" {
                            let mut old_prot: DWORD = 0;
                            if VirtualProtect(ft_p as *mut c_void, 8, PAGE_EXECUTE_READWRITE, &mut old_prot) != 0 {
                                ORIG_CREATE_FILE_W.store(*ft_p, Ordering::Release);
                                *ft_p = hooked_create_file_w as usize;
                                let _ = VirtualProtect(ft_p as *mut c_void, 8, old_prot, &mut old_prot);
                                return true;
                            }
                        }
                    }
                }
                oft_p = oft_p.add(1);
                ft_p = ft_p.add(1);
            }
        }
        desc += 20;
    }
    false
}

unsafe fn get_exe_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    let n = GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32) as usize;
    if n == 0 || n >= buf.len() { return None; }
    let s = String::from_utf16_lossy(&buf[..n]);
    Path::new(&s).parent().map(|p| p.to_path_buf())
}

unsafe fn init_patch() {
    if HOOKS_INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Some(exe_dir) = get_exe_dir() else { return; };
    let zh_dir = exe_dir.join("zhCN");
    if !zh_dir.is_dir() {
        return;
    }
    if zh_dir.join("debug.flag").exists() {
        let lp = zh_dir.join("loader.log");
        let _ = fs::write(&lp, "cgf_zhcn_loader v0.2.0 initialized\n");
        let _ = LOG_PATH.set(lp);
    }

    let base = GetModuleHandleW(std::ptr::null()) as usize;
    if base == 0 { return; }

    let targets = [
        (base + RVA_GR_TEXT_DRAW, hook_draw as usize, &raw mut ORIG_DRAW, "GR_Text_Draw"),
        (base + RVA_GR_TEXT_DRAW_COLOR, hook_draw_color as usize, &raw mut ORIG_DRAW_COLOR, "GR_Text_DrawColor"),
        (base + RVA_GR_TEXT_DRAW_TRANS, hook_draw_trans as usize, &raw mut ORIG_DRAW_TRANS, "GR_Text_DrawTrans"),
        (base + RVA_GR_TEXT_DRAW_EXT_TRANS_COLOR, hook_draw_ext_trans_color as usize, &raw mut ORIG_DRAW_EXT_TRANS_COLOR, "GR_Text_DrawExtTransColor"),
        (base + RVA_GR_TEXT_HEIGHT, hook_height as usize, &raw mut ORIG_HEIGHT, "GR_Text_Height"),
        (base + RVA_GR_TEXT_WIDTH, hook_width as usize, &raw mut ORIG_WIDTH, "GR_Text_Width"),
    ];
    for (addr, _, _, name) in &targets {
        let cur = std::slice::from_raw_parts(*addr as *const u8, EXPECTED_PROLOGUE.len());
        if cur != EXPECTED_PROLOGUE {
            write_log(&format!("Signature mismatch at {} ({:#x}); aborting patch safely.", name, addr));
            return;
        }
    }

    let table = TranslationTable::load(&zh_dir);
    write_log(&format!(
        "Loaded {} exact (+{} hash-nl), {} templates.",
        table.exact.len(),
        table.exact_hash_nl.len(),
        table.templates.len()
    ));
    let _ = TRANSLATIONS.set(table);

    let patched_win = zh_dir.join("data.win");
    if patched_win.is_file() {
        let mut wpath: Vec<u16> = patched_win.to_string_lossy().encode_utf16().collect();
        wpath.push(0);
        let _ = PATCHED_DATAWIN.set(wpath);
        let iat_ok = install_iat_hook_create_file_w(base);
        write_log(&format!("CreateFileW IAT hook: {}", iat_ok));
    } else {
        write_log("zhCN\\data.win missing; font redirect skipped.");
    }

    for (addr, stub, slot, name) in targets {
        let ok = install_inline_hook(addr, stub, slot);
        write_log(&format!("Hook {} at {:#x}: {}", name, addr, ok));
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(_hinst: HMODULE, reason: DWORD, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            init_patch();
        }));
    }
    1
}
