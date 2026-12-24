//! 仅响应用户主动体检。结果不带会话名、正文、对象 ID 或摘要，不落盘、不生成清理计划。
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, SystemTime};

const WEEK: Duration = Duration::from_secs(7 * 86400);
const MAX_TEXT: u64 = 12 << 30;
const MAX_INDEX: u64 = 16 << 20;
const MAX_OBJECTS: usize = 200_000;
const MAX_ENTRIES: usize = 150_000;

fn size(n: u64) -> String {
    match n {
        0..1000 => format!("{n} B"),
        1000..1_000_000 => format!("{:.1} KB", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.2} GB", n as f64 / 1e9),
    }
}
fn pct(part: u64, total: u64) -> String {
    format!("{:.1}%", 100.0 * part as f64 / total.max(1) as f64)
}
fn blocked(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "sanctum",
        "confidential",
        "private",
        "secret",
        "credential",
        "keychain",
        "customers",
        "客户",
        "私密",
        ".ontos",
        ".ssh",
        ".gnupg",
        ".aws",
        "mobile documents",
        "cloudstorage",
    ]
    .iter()
    .any(|s| lower.contains(s))
}
fn cancelled(stop: &AtomicBool) -> bool {
    stop.load(Ordering::Relaxed)
}
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && b.is_file()
        && b.nlink() == 1
}
fn open_checked(p: &Path, meta: &Metadata) -> io::Result<File> {
    // Darwin O_NOFOLLOW_ANY 同时禁止祖先目录在扫描过程中被替换为链接。
    #[cfg(target_os = "macos")]
    const NO_LINKS: i32 = 0x20000000;
    #[cfg(not(target_os = "macos"))]
    const NO_LINKS: i32 = libc::O_NOFOLLOW;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(NO_LINKS | libc::O_NONBLOCK)
        .open(p)?;
    if !same_file(meta, &f.metadata()?) {
        return Err(io::Error::other("文件变化或存在多处引用"));
    }
    Ok(f)
}

#[derive(Default)]
struct Totals {
    bytes: u64,
    files: usize,
    new_bytes: u64,
    gaps: usize,
}
struct Audit<'a> {
    home: PathBuf,
    stop: &'a AtomicBool,
    cutoff: SystemTime,
    dev: u64,
    hardlinks: HashSet<(u64, u64)>,
    items: Vec<Value>,
    notes: Vec<String>,
}
impl Audit<'_> {
    fn emit(
        &mut self,
        (category, title): (&str, &str),
        rel: &str,
        tot: Totals,
        detail: String,
        level: &str,
        mut metrics: Value,
    ) {
        if tot.files == 0 && tot.gaps == 0 && !self.home.join(rel).exists() {
            return;
        }
        let detail = if tot.gaps > 0 {
            format!("{detail} · {} 项未计入", tot.gaps)
        } else {
            detail
        };
        metrics["recentBytes"] = json!(tot.new_bytes);
        metrics["fileCount"] = json!(tot.files);
        self.items.push(
            json!({"category":category,"title":title,"path":self.home.join(rel).to_string_lossy(),
            "bytes":tot.bytes,"level":level,"detail":detail,"metrics":metrics}),
        );
    }
    // 仅从已知根目录向下统计，不跟随符号链接，不跨卷。按磁盘块计量，硬链接只记一次。
    fn collect(&mut self, rel: &str, mut visit: impl FnMut(&Path, &Metadata)) -> Totals {
        let mut tot = Totals::default();
        let mut root = self.home.clone();
        for name in Path::new(rel).components() {
            root.push(name);
            match fs::symlink_metadata(&root) {
                Ok(m) if !m.is_symlink() && m.dev() == self.dev => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return tot,
                _ => {
                    tot.gaps += 1;
                    return tot;
                }
            }
        }
        let mut stack = vec![(root, 0)];
        let mut count = 0;
        while let Some((p, depth)) = stack.pop() {
            if cancelled(self.stop) {
                break;
            }
            let Ok(m) = fs::symlink_metadata(&p) else {
                tot.gaps += 1;
                continue;
            };
            if m.is_symlink() || m.dev() != self.dev {
                continue;
            }
            if m.is_file() {
                if m.nlink() > 1 && !self.hardlinks.insert((m.dev(), m.ino())) {
                    continue;
                }
                let bytes = m.blocks().saturating_mul(512);
                tot.files += 1;
                tot.bytes = tot.bytes.saturating_add(bytes);
                if m.created().is_ok_and(|d| d >= self.cutoff) {
                    tot.new_bytes = tot.new_bytes.saturating_add(bytes)
                }
                visit(&p, &m);
            } else if m.is_dir() {
                if depth >= 18 {
                    tot.gaps += 1;
                    continue;
                }
                let Ok(dir) = fs::read_dir(&p) else {
                    tot.gaps += 1;
                    continue;
                };
                for item in dir {
                    if cancelled(self.stop) {
                        return tot;
                    }
                    if count >= MAX_ENTRIES {
                        tot.gaps += 1;
                        break;
                    }
                    count += 1;
                    let Ok(item) = item else {
                        tot.gaps += 1;
                        continue;
                    };
                    if !blocked(&item.file_name().to_string_lossy()) {
                        stack.push((item.path(), depth + 1))
                    }
                }
            }
        }
        tot
    }
    fn simple(&mut self, rel: &str, title: &str, category: &str, kind: &str) {
        let t = self.collect(rel, |_, _| {});
        let detail = format!(
            "{kind} · {} 个文件 · 近 7 天新建 {}",
            t.files,
            size(t.new_bytes)
        );
        self.emit((category, title), rel, t, detail, "protected", json!({}));
    }
    fn sessions(&mut self, rel: &str, title: &str) {
        let (mut logs, mut raw, mut packed) = (Vec::new(), 0, 0);
        let cutoff = self.cutoff;
        let tot = self.collect(rel, |path, meta| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.ends_with(".jsonl.zst") {
                packed += meta.blocks() * 512
            } else if name.ends_with(".jsonl") {
                raw += meta.blocks() * 512;
                if name.starts_with("rollout-")
                    && meta.nlink() == 1
                    && let Ok(time) = meta.modified()
                    && time >= cutoff
                {
                    logs.push((time, path.to_owned(), meta.clone()));
                }
            }
        });
        logs.sort_unstable_by_key(|item| std::cmp::Reverse(item.0));
        let mut m = Media::default();
        let mut quota = MAX_TEXT;
        let mut n = 0;
        for (_, path, meta) in logs.iter().take(4096) {
            if cancelled(self.stop) {
                break;
            }
            if meta.len() > quota {
                continue;
            }
            quota -= meta.len();
            if let Ok(mut f) = open_checked(path, meta)
                && let Ok(scan) = media_from(&mut (&mut f).take(meta.len()), self.stop)
                && f.metadata().is_ok_and(|after| same_file(meta, &after))
                && scan.text == meta.len()
            {
                n += 1;
                m.merge(scan);
            }
        }
        if cancelled(self.stop) {
            return;
        }
        let mut info = format!(
            "近 7 天新建 {} · JSONL {} · Zstd {}",
            size(tot.new_bytes),
            size(raw),
            size(packed)
        );
        if !logs.is_empty() {
            info.push_str(&format!(
                "\n近 7 天修改的日志已分析 {}/{} 份 · 图片 {} · 音频 {}",
                n,
                logs.len(),
                size(m.images),
                size(m.audio)
            ));
            let media = m.images + m.audio;
            self.notes.push(format!(
                "{title}的 {} 日志文本中，媒体占 {}。同一文件内重复媒体 {}（占媒体 {}）。上下文压缩记录共 {}，含重复媒体 {}。",
                size(m.text), pct(media, m.text), size(m.repeat), pct(m.repeat, media), size(m.compacted), size(m.replayed)
            ));
            if m.limited || n != logs.len() {
                self.notes.push(format!(
                    "{title} 只统计稳定、可读且在扫描预算内的记录，重复量是下限。"
                ))
            }
        }
        // rawBytes、packedBytes 是磁盘分配量。媒体占比使用成功分析的原始日志长度作分母。
        self.emit(
            ("Codex", title),
            rel,
            tot,
            info,
            "protected",
            json!({
                "rawBytes": raw,
                "packedBytes": packed,
                "analyzedFiles": n,
                "eligibleFiles": logs.len(),
                "textBytes": m.text,
                "imageBytes": m.images,
                "audioBytes": m.audio,
                "duplicateBytes": m.repeat,
                "compactedBytes": m.compacted,
                "compactedDuplicateBytes": m.replayed,
            }),
        );
    }
}

#[derive(Default)]
struct Media {
    images: u64,
    audio: u64,
    text: u64,
    compacted: u64,
    repeat: u64,
    replayed: u64,
    limited: bool,
}
impl Media {
    fn merge(&mut self, x: Self) {
        self.text += x.text;
        self.compacted += x.compacted;
        self.images += x.images;
        self.audio += x.audio;
        self.repeat += x.repeat;
        self.replayed += x.replayed;
        self.limited |= x.limited;
    }
}

struct Encoded {
    audio: bool,
    len: u64,
    digest: Sha256,
}
fn data_header(p: &[u8]) -> Option<(bool, usize)> {
    let (audio, subtype) = if let Some(s) = p.strip_prefix(b"data:image/") {
        (false, s)
    } else {
        (true, p.strip_prefix(b"data:audio/")?)
    };
    let len = subtype.iter().take(45).position(|&v| v == b';')?;
    (len > 0
        && subtype[len..].starts_with(b";base64,")
        && subtype[..len]
            .iter()
            .all(|v| v.is_ascii_alphanumeric() || b"._+-".contains(v)))
    .then_some((audio, 11 + len + 8))
}
fn trim_space(p: &[u8]) -> &[u8] {
    let n = p
        .iter()
        .take(16)
        .take_while(|&&c| matches!(c, b' ' | b'\t' | b'\r'))
        .count();
    &p[n..]
}

// 保留少量前瞻，避免 data URI 跨缓冲区时漏计，超长单行也不会整体载入内存。
fn media_from(input: &mut impl Read, stop: &AtomicBool) -> io::Result<Media> {
    const LOOK: usize = 96;
    let mut buf = vec![0u8; 256 * 1024 + LOOK];
    let mut count = 0;
    let mut out = Media::default();
    let mut token: Option<Encoded> = None;
    let mut seen = HashSet::new();
    let mut compacted = None;
    let mut line_start = 0;
    loop {
        if cancelled(stop) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let offset = out.text - count as u64;
        let n = input.read(&mut buf[count..])?;
        count += n;
        let end = if n == 0 {
            count
        } else {
            count.saturating_sub(LOOK)
        };
        let mut i = 0;
        out.text += n as u64;
        while i < end {
            if let Some(t) = token.as_mut() {
                let a = i;
                while i < end
                    && (buf[i].is_ascii_alphanumeric() || matches!(buf[i], b'+' | b'/' | b'='))
                {
                    i += 1
                }
                t.digest.update(&buf[a..i]);
                t.len += (i - a) as u64;
                if i == end {
                    break;
                }
                if t.len >= 4 {
                    if t.audio {
                        out.audio += t.len
                    } else {
                        out.images += t.len
                    }
                    let key = (t.audio, <[u8; 32]>::from(t.digest.finalize_reset()));
                    if seen.contains(&key) {
                        out.repeat += t.len;
                        if compacted == Some(true) {
                            out.replayed += t.len
                        }
                    } else if seen.len() < 65536 {
                        seen.insert(key);
                    } else {
                        out.limited = true
                    }
                }
                token = None;
            }
            let tail = &buf[i..count];
            match tail[0] {
                b'\n' => {
                    let next = offset + i as u64 + 1;
                    if compacted == Some(true) {
                        out.compacted += next - line_start;
                    }
                    line_start = next;
                    compacted = None;
                }
                b'"' if compacted.is_none() && tail.starts_with(b"\"type\"") => {
                    if let Some(value) = trim_space(&tail[6..]).strip_prefix(b":") {
                        compacted = Some(trim_space(value).starts_with(b"\"compacted\""))
                    }
                }
                b'd' => {
                    if let Some((audio, h)) = data_header(tail) {
                        token = Some(Encoded {
                            audio,
                            len: 0,
                            digest: Sha256::new(),
                        });
                        i += h;
                        continue;
                    }
                }
                _ => (),
            }
            i += 1;
        }
        if n == 0 {
            break;
        }
        buf.copy_within(i..count, 0);
        count -= i;
    }
    if compacted == Some(true) {
        out.compacted += out.text - line_start;
    }
    Ok(out)
}

type Oid = [u8; 20];
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Codex,
    Archive,
    Claude,
    Other,
}
type Index = HashMap<Oid, Source>;

fn read_index(path: &Path, m: &Metadata, quota: &mut u64) -> Option<Vec<u8>> {
    if m.len() > MAX_INDEX || m.len() > *quota {
        return None;
    }
    *quota -= m.len();
    let mut f = open_checked(path, m).ok()?;
    let mut bytes = Vec::with_capacity(m.len() as usize);
    (&mut f).take(m.len()).read_to_end(&mut bytes).ok()?;
    (bytes.len() == m.len() as usize && same_file(m, &f.metadata().ok()?)).then_some(bytes)
}

fn number(p: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(p.get(at..at + 4)?.try_into().ok()?) as usize)
}
fn content_kind(name: &str) -> Source {
    let clean = name
        .strip_prefix(".codex/")
        .or_else(|| name.strip_prefix(".claude/"))
        .unwrap_or(name);
    if blocked(clean) {
        return Source::Other;
    }
    let Some((dir, base)) = clean.split_once('/') else {
        return Source::Other;
    };
    match dir {
        "sessions" | "archived_sessions"
            if (base.ends_with(".jsonl") || base.ends_with(".jsonl.zst"))
                && base
                    .rsplit('/')
                    .next()
                    .is_some_and(|s| s.starts_with("rollout-")) =>
        {
            if dir == "sessions" {
                Source::Codex
            } else {
                Source::Archive
            }
        }
        "projects" if base.ends_with(".jsonl") => Source::Claude,
        _ => Source::Other,
    }
}

// DIRC v2 只保留对象 ID 对应的来源类别。路径不进入结果，未能匹配的对象不推断来源。
fn git_index(x: &[u8], stop: &AtomicBool) -> Option<Index> {
    let count = number(x, 8)?;
    if !x.starts_with(b"DIRC")
        || number(x, 4)? != 2
        || count > MAX_OBJECTS
        || count.saturating_mul(64) > x.len()
    {
        return None;
    }
    let mut map = Index::new();
    let mut at = 12;
    for _ in 0..count {
        if cancelled(stop) {
            return None;
        }
        let oid: Oid = x.get(at + 40..at + 60)?.try_into().ok()?;
        let flags = u16::from_be_bytes(x.get(at + 60..at + 62)?.try_into().ok()?);
        if flags & 0x4000 != 0 {
            return None;
        }
        let tail = x.get(at + 62..)?;
        let end = tail.iter().position(|&c| c == 0)?;
        if (flags & 0xfff) as usize != end.min(4095) {
            return None;
        }
        let source = std::str::from_utf8(&tail[..end]).map_or(Source::Other, content_kind);
        map.entry(oid)
            .and_modify(|s| {
                if *s != source {
                    *s = Source::Other
                }
            })
            .or_insert(source);
        at += (62 + end + 1).next_multiple_of(8);
        if at > x.len() {
            return None;
        }
    }
    Some(map)
}

// Git pack-index v2 的偏移表以对象 ID 排序。重排为物理顺序后计算区间，不解压任何会话对象。
fn pack_offsets(x: &[u8], length: u64, stop: &AtomicBool) -> Option<Vec<(u64, Oid)>> {
    let count = number(x, 1028)?;
    if !x.starts_with(b"\xfftOc") || number(x, 4)? != 2 || count > MAX_OBJECTS || length < 32 {
        return None;
    }
    let table = 1032 + 24 * count;
    let large = table + count * 4;
    if x.len() < large + 40 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for j in 0..count {
        if cancelled(stop) {
            return None;
        }
        let j0 = 1032 + 20 * j;
        let oid = x.get(j0..j0 + 20)?.try_into().ok()?;
        let v = number(x, table + 4 * j)?;
        let offset = if v >= 0x8000_0000 {
            let p = large + 8 * (v - 0x8000_0000);
            if p + 8 > x.len() - 40 {
                return None;
            }
            u64::from_be_bytes(x.get(p..p + 8)?.try_into().ok()?)
        } else {
            v as u64
        };
        if offset < 12 || offset >= length - 20 {
            return None;
        }
        entries.push((offset, oid))
    }
    entries.sort_unstable_by_key(|v| v.0);
    if entries.windows(2).any(|v| v[0].0 == v[1].0) {
        return None;
    }
    Some(entries)
}

#[derive(Default)]
struct Store {
    baseline: Option<(PathBuf, Metadata)>,
    packs: HashMap<PathBuf, u64>,
    indices: Vec<(PathBuf, Metadata)>,
}
impl Audit<'_> {
    fn cursor(&mut self) {
        let rel = "Library/Application Support/Cursor/snapshots";
        let root = self.home.join(rel);
        let mut stores = HashMap::<PathBuf, Store>::new();
        let mut alternatives = Vec::new();
        let mut temp = 0u64;
        let mut tot = self.collect(rel, |p, m| {
            let Ok(r) = p.strip_prefix(&root) else { return };
            let path: Vec<_> = r.iter().map(|s| s.to_str().unwrap_or_default()).collect();
            match path.as_slice() {
                ["codebases", _, "secondary-index"] => alternatives.push((p.to_owned(), m.clone())),
                ["stores" | "roots", _, "secondary-index-baseline"] => {
                    stores
                        .entry(root.join(path[0]).join(path[1]))
                        .or_default()
                        .baseline = Some((p.to_owned(), m.clone()));
                }
                ["stores" | "roots", _, "objects", "pack", file] => {
                    let s = stores.entry(root.join(path[0]).join(path[1])).or_default();
                    if file.starts_with(".tmp") {
                        temp = temp.saturating_add(m.blocks() * 512)
                    } else if file.starts_with("pack-") && file.ends_with(".pack") {
                        s.packs.insert(p.to_owned(), m.len());
                    } else if file.starts_with("pack-") && file.ends_with(".idx") {
                        s.indices.push((p.to_owned(), m.clone()))
                    }
                }
                _ => (),
            }
        });
        let mut quota = 128 << 20;
        let mut other = Index::new();
        let stop = self.stop;
        let load = |x: (PathBuf, Metadata), budget: &mut u64| {
            read_index(&x.0, &x.1, budget).and_then(|v| git_index(&v, stop))
        };
        for item in alternatives {
            if cancelled(stop) {
                return;
            }
            if let Some(ids) = load(item, &mut quota)
                && ids.len() + other.len() <= MAX_OBJECTS
            {
                for (oid, s) in ids {
                    other
                        .entry(oid)
                        .and_modify(|v| {
                            if *v != s {
                                *v = Source::Other
                            }
                        })
                        .or_insert(s);
                }
            } else {
                tot.gaps += 1
            }
        }
        let (mut codex, mut archived, mut claude, mut repeated) = (0u64, 0u64, 0u64, 0u64);
        let mut packs = 0usize;
        let mut parsed = 0usize;
        for mut store in stores.into_values() {
            if cancelled(stop) {
                return;
            }
            packs += store.packs.len();
            let mut here = Index::new();
            if let Some(x) = store.baseline {
                match load(x, &mut quota) {
                    Some(ids) => here = ids,
                    None => tot.gaps += 1,
                }
            }
            let mut seen = HashSet::new();
            store.indices.sort_unstable_by(|x, y| x.0.cmp(&y.0));
            for (path, m) in store.indices {
                if cancelled(stop) {
                    return;
                }
                let Some(&length) = store.packs.get(&path.with_extension("pack")) else {
                    continue;
                };
                let Some(entries) =
                    read_index(&path, &m, &mut quota).and_then(|x| pack_offsets(&x, length, stop))
                else {
                    continue;
                };
                parsed += 1;
                let mut end = length - 20;
                for (start, id) in entries.into_iter().rev() {
                    let span = end - start;
                    end = start;
                    if seen.contains(&id) {
                        repeated = repeated.saturating_add(span);
                    } else if seen.len() < MAX_OBJECTS {
                        seen.insert(id);
                    }
                    let dest = match here.get(&id).or_else(|| other.get(&id)) {
                        Some(Source::Codex) => &mut codex,
                        Some(Source::Archive) => &mut archived,
                        Some(Source::Claude) => &mut claude,
                        _ => continue,
                    };
                    *dest = dest.saturating_add(span);
                }
            }
        }
        let info = if tot.files == 0 && tot.gaps == 0 {
            "未发现本地快照文件".to_string()
        } else {
            format!(
                "对象包已解析 {parsed}/{packs} · 临时包 {}\n索引匹配 Codex {}、归档 {}、Claude {}",
                size(temp),
                size(codex),
                size(archived),
                size(claude)
            )
        };
        if tot.files > 0 {
            self.notes.push(format!(
                "Cursor 快照中同库重复对象约 {}。匹配按索引路径和包内区间估算，无法据此判断是否发过消息或上传了数据。请保留对象包及索引。",
                size(repeated)
            ));
        }
        self.emit(
            ("Cursor", "Cursor / Grok Build 快照"),
            rel,
            tot,
            info,
            if temp > 0 || parsed != packs {
                "review"
            } else {
                "protected"
            },
            json!({
                "packCount": packs,
                "parsedPacks": parsed,
                "temporaryBytes": temp,
                "codexBytes": codex,
                "archiveBytes": archived,
                "claudeBytes": claude,
            }),
        );
    }
}

pub fn scan(home: &Path, cancel: &Arc<AtomicBool>) -> Value {
    if cancelled(cancel) {
        return json!({"items":[],"notes":["体检已取消。"],"cancelled":true});
    }
    if !home.is_absolute()
        || home.parent().is_none()
        || home.components().any(|c| c == Component::ParentDir)
        || home.ancestors().any(|p| {
            p != Path::new("/tmp")
                && p != Path::new("/var")
                && fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink())
        })
    {
        return json!({"items":[],"notes":["无法安全定位用户目录。"],"cancelled":false});
    }
    let Ok(home) = home.canonicalize() else {
        return json!({"items":[],"notes":["未找到用户目录。"],"cancelled":false});
    };
    let Ok(m) = home.metadata() else {
        return json!({"items":[],"notes":["无法访问用户目录。"],"cancelled":false});
    };
    let mut a = Audit {
        home,
        stop: cancel,
        cutoff: SystemTime::now() - WEEK,
        dev: m.dev(),
        hardlinks: HashSet::new(),
        items: Vec::new(),
        notes: Vec::new(),
    };
    a.sessions(".codex/sessions", "Codex 会话");
    a.sessions(".codex/archived_sessions", "Codex 归档");
    a.cursor();
    for (rel, title, category, kind) in [
        (
            ".codex/thread_history_1.sqlite",
            "线程历史数据库",
            "Codex",
            "现存数据库",
        ),
        (".claude/projects", "Claude 项目记录", "Claude", "项目历史"),
        (
            "Library/Application Support/obsidian/IndexedDB",
            "Obsidian 共享存储",
            "Obsidian",
            "多个笔记库可能共用",
        ),
        (
            ".local/share/noos/backups",
            "Noos 备份",
            "Noos",
            "未判定是否到期",
        ),
        (
            ".local/share/noos/runtime.sqlite3",
            "Noos 运行库",
            "Noos",
            "现存数据库",
        ),
    ] {
        if cancelled(cancel) {
            break;
        }
        a.simple(rel, title, category, kind)
    }
    if cancelled(cancel) {
        return json!({"items":[],"notes":["体检已取消。"],"cancelled":true});
    }
    a.notes.push("仅本机只读统计。近 7 天按创建时间统计仍保留的文件，不代表净增长。仅分析近期修改的 Codex 原始日志，每类至多 4,096 份、12 GiB，不解压历史或读取数据库、笔记与私密库。媒体和重复量均包含在上级文件中，不能当作可释放空间。".into());
    json!({"items":a.items,"notes":a.notes,"cancelled":false})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::AtomicUsize;
    fn home() -> PathBuf {
        static I: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "orbit-ai-fixture-{}-{}",
            std::process::id(),
            I.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        root.canonicalize().unwrap()
    }
    fn put(p: impl AsRef<Path>, x: impl AsRef<[u8]>) {
        let p = p.as_ref();
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, x).unwrap();
    }
    #[test]
    fn media_split_across_short_reads_counts_only_subsequent_copies() {
        struct Tiny(&'static [u8]);
        impl Read for Tiny {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = buf.len().min(3);
                self.0.read(&mut buf[..n])
            }
        }
        let raw =
            br#"{"type":"response_item","output":["data:image/png;base64,QUJDRA==","data:audio/mpeg;base64,ZmFrZQ=="]}
{"type": "compacted","output":"data:audio/mpeg;base64,ZmFrZQ=="}
{"type":"other","output":"data:image/png;base64,QUJDRA=="}
"#;
        let out = media_from(&mut Tiny(raw), &AtomicBool::new(false)).unwrap();
        assert_eq!(
            (out.text, out.images, out.audio, out.repeat, out.replayed),
            (raw.len() as u64, 16, 16, 16, 8)
        );
        let single = media_from(&mut &raw[..], &AtomicBool::new(false)).unwrap();
        assert_eq!(single.repeat, out.repeat);
        assert_eq!(single.replayed, out.replayed);
        let compact_bytes = raw.split(|&x| x == b'\n').nth(1).unwrap().len() as u64 + 1;
        assert_eq!(single.compacted, compact_bytes);
        assert_eq!(out.compacted, compact_bytes);
    }
    #[test]
    fn handles_large_records_and_cancellation() {
        let mut row = vec![b' '; 262140];
        row.extend_from_slice(b"data:image/png;base64,");
        row.extend(std::iter::repeat_n(b'A', 900_000));
        row.push(b'"');
        let m = media_from(&mut row.as_slice(), &AtomicBool::new(false)).unwrap();
        assert_eq!(m.images, 900_000);
        assert!(media_from(&mut row.as_slice(), &AtomicBool::new(true)).is_err());
        assert_eq!(
            scan(Path::new("/unused"), &Arc::new(AtomicBool::new(true)))["cancelled"],
            true
        );
    }
    #[test]
    fn skips_links_and_private_names_and_never_exports_session_text() {
        let h = home();
        let root = h.join(".codex/sessions/2026/01/01");
        put(
            root.join("rollout-hidden_title.jsonl"),
            br#"{"type":"event_msg","note":"NEVER_LEAK", "data":"data:audio/wav;base64,QUJDRA=="}"#,
        );
        put(
            root.join("rollout-history.jsonl.zst"),
            b"data:audio/wav;base64,QUJDRA==",
        );
        put(
            root.join("CONFIDENTIAL/rollout-skip.jsonl"),
            b"data:audio/wav;base64,QUJDRA==",
        );
        put(
            root.join("rollout-sanctum.jsonl"),
            b"data:audio/wav;base64,QUJDRA==",
        );
        put(h.join("outside.jsonl"), b"data:audio/wav;base64,QUJDRA==");
        symlink(h.join("outside.jsonl"), root.join("rollout-link.jsonl")).unwrap();
        symlink(&root, h.join(".claude")).unwrap();
        let report = scan(&h, &Arc::new(AtomicBool::new(false)));
        let text = report.to_string();
        assert!(text.contains("音频 8 B"), "{text}");
        assert!(text.contains("1/1"));
        assert!(
            !text.contains("hidden_title")
                && !text.contains("NEVER_LEAK")
                && !text.contains("QUJDRA")
        );
        assert!(root.join("rollout-hidden_title.jsonl").exists());
    }
    #[test]
    fn chart_metrics_are_numeric_and_separate_disk_blocks_from_recent_log_content() {
        let h = home();
        let log = b"{\"type\":\"response_item\",\"image\":\"data:image/png;base64,QUJDRA==\",\"audio\":\"data:audio/mpeg;base64,ZmFrZQ==\"}\n";
        let compact = b"{\"type\":\"compacted\",\"audio\":\"data:audio/mpeg;base64,ZmFrZQ==\"}\n";
        let bytes = [log.as_slice(), compact.as_slice()].concat();
        for rel in [".codex/sessions", ".codex/archived_sessions"] {
            put(h.join(rel).join("rollout-demo.jsonl"), &bytes);
            put(h.join(rel).join("rollout-tiny.jsonl.zst"), b"opaque");
        }
        put(h.join(".codex/thread_history_1.sqlite"), b"opaque");
        let output = scan(&h, &Arc::new(AtomicBool::new(false)));
        let encoded = serde_json::to_vec(&output).unwrap();
        let report: Value = serde_json::from_slice(&encoded).unwrap();
        let rows = report["items"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for (ix, rel) in [".codex/sessions", ".codex/archived_sessions"]
            .iter()
            .enumerate()
        {
            let metrics = &rows[ix]["metrics"];
            let raw = fs::metadata(h.join(rel).join("rollout-demo.jsonl"))
                .unwrap()
                .blocks()
                * 512;
            let packed = fs::metadata(h.join(rel).join("rollout-tiny.jsonl.zst"))
                .unwrap()
                .blocks()
                * 512;
            assert_eq!(rows[ix]["bytes"], raw + packed);
            assert_eq!(metrics["rawBytes"], raw);
            assert_eq!(metrics["packedBytes"], packed);
            assert_eq!(metrics["fileCount"], 2);
            assert_eq!(metrics["analyzedFiles"], 1);
            assert_eq!(metrics["eligibleFiles"], 1);
            assert_eq!(metrics["textBytes"], bytes.len());
            assert_eq!(metrics["imageBytes"], 8);
            assert_eq!(metrics["audioBytes"], 16);
            assert_eq!(metrics["duplicateBytes"], 8);
            assert_eq!(metrics["compactedBytes"], compact.len());
            assert_eq!(metrics["compactedDuplicateBytes"], 8);
            assert!(metrics.as_object().unwrap().values().all(Value::is_u64));
            assert!(metrics["recentBytes"].as_u64().unwrap() <= raw + packed);
        }
        assert_eq!(rows[2]["metrics"]["fileCount"], 1);
        assert!(rows[2]["metrics"].get("textBytes").is_none());
        assert!(rows[2]["metrics"]["recentBytes"].is_u64());
    }
    #[test]
    fn cursor_uses_index_offsets_without_unpacking_conversations() {
        let h = home();
        let root = h.join("Library/Application Support/Cursor/snapshots/stores/a");
        let pack = root.join("objects/pack");
        let mut baseline = b"DIRC\0\0\0\x02\0\0\0\x03".to_vec();
        for (i, path) in [
            "sessions/2026/01/01/rollout-abc.jsonl.zst",
            "projects/agent/123.jsonl",
            "archived_sessions/rollout-abc.jsonl",
        ]
        .iter()
        .enumerate()
        {
            let mut e = vec![0; 62];
            e[40..60].fill((i + 1) as u8);
            e[60..62].copy_from_slice(&(path.len() as u16).to_be_bytes());
            e.extend_from_slice(path.as_bytes());
            e.push(0);
            e.resize(e.len().next_multiple_of(8), 0);
            baseline.extend(e)
        }
        put(root.join("secondary-index-baseline"), baseline);
        let mut idx = vec![0u8; 1032 + 28 * 3 + 8 + 40];
        idx[..8].copy_from_slice(b"\xfftOc\0\0\0\x02");
        idx[1028..1032].copy_from_slice(&3u32.to_be_bytes());
        for (j, v) in [0x8000_0000u32, 12, 32].iter().enumerate() {
            idx[1032 + 20 * j..1052 + 20 * j].fill((j + 1) as u8);
            idx[1104 + 4 * j..1108 + 4 * j].copy_from_slice(&v.to_be_bytes());
        }
        idx[1116..1124].copy_from_slice(&62u64.to_be_bytes());
        put(pack.join("pack-sample.idx"), idx);
        put(pack.join("pack-sample.pack"), [0u8; 122]);
        put(pack.join(".tmp-orphan"), [0u8; 4]);
        let value = scan(&h, &Arc::new(AtomicBool::new(false)));
        assert_eq!(value["items"][0]["level"], "review");
        let metrics = &value["items"][0]["metrics"];
        assert_eq!(metrics["fileCount"], 4);
        assert_eq!(metrics["packCount"], 1);
        assert_eq!(metrics["parsedPacks"], 1);
        assert_eq!(
            metrics["temporaryBytes"],
            fs::metadata(pack.join(".tmp-orphan")).unwrap().blocks() * 512
        );
        assert_eq!(metrics["codexBytes"], 40);
        assert_eq!(metrics["archiveBytes"], 30);
        assert_eq!(metrics["claudeBytes"], 20);
        assert!(metrics.as_object().unwrap().values().all(Value::is_u64));
        assert!(
            value
                .to_string()
                .contains("Codex 40 B、归档 30 B、Claude 20 B"),
            "{value}"
        );
        assert!(!value.to_string().contains("rollout-abc"));
        assert!(pack.join(".tmp-orphan").exists());
    }
    #[test]
    fn empty_cursor_snapshot_chart_has_no_phantom_bytes() {
        let h = home();
        fs::create_dir_all(h.join("Library/Application Support/Cursor/snapshots")).unwrap();
        let report = scan(&h, &Arc::new(AtomicBool::new(false)));
        let row = &report["items"][0];
        assert_eq!(row["bytes"], 0);
        assert_eq!(row["level"], "protected");
        assert!(
            row["metrics"]
                .as_object()
                .unwrap()
                .values()
                .all(|n| n.as_u64() == Some(0))
        );
    }
    #[test]
    fn allows_home_path_containing_substring_like_secretary() {
        let base = home();
        let h = base.join("secretary");
        put(h.join(".codex/thread_history_1.sqlite"), b"opaque");
        let report = scan(&h, &Arc::new(AtomicBool::new(false)));
        let rows = report["items"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{report}");
        assert!(!report["notes"].to_string().contains("无法安全定位用户目录"));
    }
    #[test]
    fn invalid_indexes_do_not_produce_attribution() {
        let stop = AtomicBool::new(false);
        for data in [
            b"garbage".as_slice(),
            b"DIRC\0\0\0\x02\xff\xff\xff\xff",
            &[0; 1200],
        ] {
            assert!(git_index(data, &stop).is_none());
            assert!(pack_offsets(data, 122, &stop).is_none());
        }
        let mut idx = vec![0; 1200];
        idx[..8].copy_from_slice(b"\xfftOc\0\0\0\x02");
        idx[1028..1032].copy_from_slice(&1u32.to_be_bytes());
        idx[1056..1060].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(pack_offsets(&idx, 122, &stop).is_none());
    }
}
