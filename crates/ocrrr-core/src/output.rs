//! Output: blocks to html/txt/md/json, dedupe, pinyin/romanization filters, cleanup rules,
//! EPUB export (port of the Python helpers of the same names).
//!
//! A "block" is an HTML paragraph string (`<p>line<br>\nline</p>`), the unit the Python pipeline
//! passed around; every writer here works on blocks.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::OutputFormat;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CleanupRule {
    pub pattern: String,
    pub replacement: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

impl CleanupRule {
    pub fn new(pattern: impl Into<String>, replacement: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            replacement: replacement.into(),
            enabled: true,
        }
    }
}

/// Rules from a Python-style cleanup file: a JSON list of `{pattern, replacement, enabled}`, or
/// `{"replacements": [[pattern, replacement], ...]}`.
pub fn parse_cleanup_rules(json: &str) -> anyhow::Result<Vec<CleanupRule>> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    match value {
        serde_json::Value::Array(_) => Ok(serde_json::from_value(value)?),
        serde_json::Value::Object(map) => {
            let mut rules = Vec::new();
            if let Some(serde_json::Value::Array(items)) = map.get("replacements") {
                for item in items {
                    if let Some(pair) = item.as_array() {
                        if let (Some(p), Some(r)) = (
                            pair.first().and_then(|v| v.as_str()),
                            pair.get(1).and_then(|v| v.as_str()),
                        ) {
                            rules.push(CleanupRule::new(p, r));
                        }
                    }
                }
            }
            Ok(rules)
        }
        _ => anyhow::bail!("cleanup file must be a JSON list or object"),
    }
}

// ---------------------------------------------------------------------------------------------
// Natural sort

/// Natural ordering: digit runs compare by value, text case-insensitively ("2.png" < "10.png").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for ch in s.chars() {
            let digit = ch.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(ch),
                _ => out.push((digit, ch.to_string())),
            }
        }
        out
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(cb.iter()) {
        let ord = if x.0 && y.0 {
            let (xt, yt) = (x.1.trim_start_matches('0'), y.1.trim_start_matches('0'));
            xt.len()
                .cmp(&yt.len())
                .then_with(|| xt.cmp(yt))
                .then_with(|| x.1.len().cmp(&y.1.len()))
        } else {
            x.1.to_lowercase().cmp(&y.1.to_lowercase())
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ca.len().cmp(&cb.len()).then_with(|| a.cmp(b))
}

// ---------------------------------------------------------------------------------------------
// Escaping and plain text

/// `_html_escape`: only `& < >`.
pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn html_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("static regex"))
}

/// `_html_blocks_to_plain_text`.
pub fn blocks_to_plain_text(blocks: &[String]) -> String {
    static BR: OnceLock<Regex> = OnceLock::new();
    static PP: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    let text = blocks.join("\n\n");
    let text = re(&BR, r"(?i)<br\s*/?>").replace_all(&text, "\n");
    let text = re(&PP, r"(?i)</p>\s*<p>").replace_all(&text, "\n\n");
    let text = re(&TAG, r"<[^>]+>").replace_all(&text, "");
    html_unescape(&text).trim().to_string()
}

/// `_blocks_to_json_text`.
pub fn blocks_to_json_text(blocks: &[String], image_base: &str, model: &str) -> String {
    let value = serde_json::json!({
        "image": image_base,
        "model": model,
        "blocks": blocks_to_plain_text(blocks),
    });
    serde_json::to_string_pretty(&value).expect("json")
}

/// The HTML document the Python pipeline wrote.
pub fn blocks_to_html_document(blocks: &[String], title: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n  <meta charset=\"UTF-8\">\n  <title>{}</title>\n</head>\n<body>\n{}\n</body>\n</html>",
        html_escape(title),
        blocks.concat()
    )
}

/// Render blocks in the chosen format. Returns the file content.
pub fn render_blocks(
    format: OutputFormat,
    blocks: &[String],
    image_base: &str,
    model: &str,
) -> String {
    match format {
        OutputFormat::Json => blocks_to_json_text(blocks, image_base, model),
        OutputFormat::Md | OutputFormat::Txt => blocks_to_plain_text(blocks),
        OutputFormat::Html => blocks_to_html_document(blocks, image_base),
    }
}

/// Plain paragraphs to `<p>` blocks (escaped).
pub fn paragraphs_to_blocks(paragraphs: &[String]) -> Vec<String> {
    paragraphs
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", html_escape(p).replace('\n', "<br>\n")))
        .collect()
}

/// `annotation_to_html_blocks`: text to `<p>` blocks, blank lines separating paragraphs, line
/// breaks kept as `<br>`, optionally dropping pinyin / romanization lines.
pub fn text_to_blocks(text: &str, skip_pinyin: bool, skip_romanization: bool) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut paragraphs = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if skip_pinyin && looks_like_pinyin_line(line) {
            continue;
        }
        if skip_romanization && looks_like_romanization_line(line) {
            continue;
        }
        if !line.is_empty() {
            current.push(html_escape(line));
        } else if !current.is_empty() {
            paragraphs.push(format!("<p>{}</p>", current.join("<br>\n")));
            current.clear();
        }
    }
    if !current.is_empty() {
        paragraphs.push(format!("<p>{}</p>", current.join("<br>\n")));
    }
    paragraphs
}

// ---------------------------------------------------------------------------------------------
// Pinyin / romanization filters (ported from ocr_pipeline.py)

const PINYIN_SYLLABLES: &str = "a ai an ang ao ba bai ban bang bao bei ben beng bi bian biao bie bin bing bo bu ca cai can cang cao ce cen ceng cha chai chan chang chao che chen cheng chi chong chou chu chuai chuan chuang chui chun chuo ci cong cou cu cuan cui cun cuo da dai dan dang dao de dei den deng di dia dian diao die ding diu dong dou du duan dui dun duo e ei en eng er fa fan fang fei fen feng fo fou fu ga gai gan gang gao ge gei gen geng gong gou gu gua guai guan guang gui gun guo ha hai han hang hao he hei hen heng hong hou hu hua huai huan huang hui hun huo ji jia jian jiang jiao jie jin jing jiong jiu ju juan jue jun ka kai kan kang kao ke ken keng kong kou ku kua kuai kuan kuang kui kun kuo la lai lan lang lao le lei leng li lia lian liang liao lie lin ling liu lo long lou lu luan lue lun luo lv lü ma mai man mang mao me mei men meng mi mian miao mie min ming miu mo mou mu na nai nan nang nao ne nei nen neng ni nian niang niao nie nin ning niu nong nou nu nuan nue nuo nv nü o ou pa pai pan pang pao pei pen peng pi pian piao pie pin ping po pou pu qi qia qian qiang qiao qie qin qing qiong qiu qu quan que qun ran rang rao re ren reng ri rong rou ru ruan rui run ruo sa sai san sang sao se sen seng sha shai shan shang shao she shen sheng shi shou shu shua shuai shuan shuang shui shun shuo si song sou su suan sui sun suo ta tai tan tang tao te teng ti tian tiao tie ting tong tou tu tuan tui tun tuo wa wai wan wang wei wen weng wo wu xi xia xian xiang xiao xie xin xing xiong xiu xu xuan xue xun ya yan yang yao ye yi yin ying yo yong you yu yuan yue yun za zai zan zang zao ze zei zen zeng zha zhai zhan zhang zhao zhe zhen zheng zhi zhong zhou zhu zhua zhuai zhuan zhuang zhui zhun zhuo zi zong zou zu zuan zui zun zuo";

const TONE_CHARS: &str = "āáǎàēéěèīíǐìōóǒòūúǔùǖǘǚǜüĀÁǍÀĒÉĚÈĪÍǏÌŌÓǑÒŪÚǓÙǕǗǙǛÜ";

fn pinyin_syllables() -> &'static std::collections::HashSet<&'static str> {
    static SET: OnceLock<std::collections::HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| PINYIN_SYLLABLES.split(' ').collect())
}

fn has_cjk(line: &str) -> bool {
    line.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c))
}

fn has_digit(line: &str) -> bool {
    line.chars().any(|c| c.is_numeric())
}

/// `_looks_like_pinyin_line`.
pub fn looks_like_pinyin_line(line: &str) -> bool {
    if has_cjk(line) || has_digit(line) {
        return false;
    }
    let normalized = line.to_lowercase().replace("u:", "ü").replace('v', "ü");
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in normalized.chars() {
        if c.is_ascii_lowercase() || c == 'ü' {
            cur.push(c);
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    if tokens.is_empty() {
        return false;
    }
    let hits = tokens
        .iter()
        .filter(|t| pinyin_syllables().contains(t.as_str()))
        .count();
    line.chars().any(|c| TONE_CHARS.contains(c)) || hits as f64 / tokens.len().max(1) as f64 >= 0.75
}

/// `_looks_like_romanization_line`.
pub fn looks_like_romanization_line(line: &str) -> bool {
    static PUNCT: OnceLock<Regex> = OnceLock::new();
    if has_cjk(line) || has_digit(line) {
        return false;
    }
    let letters = line.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if letters < 3 {
        return false;
    }
    let punct = re(&PUNCT, r#"[\s,.;:'"!?()\[\]{}<>/\\|_~`^+\-]+"#);
    let meaningful = punct.replace_all(line, "");
    if meaningful.is_empty() {
        return false;
    }
    let letter_ratio = letters as f64 / meaningful.chars().count().max(1) as f64;
    let mut tokens = 0;
    let mut in_token = false;
    for c in line.chars() {
        let l = c.is_ascii_alphabetic() || TONE_CHARS.contains(c);
        if l && !in_token {
            tokens += 1;
        }
        in_token = l;
    }
    letter_ratio >= 0.75 && tokens >= 2
}

/// Drop pinyin / romanization lines from `<p>` blocks (the filters the Python applied while
/// building blocks); a paragraph left empty disappears.
pub fn filter_blocks(
    blocks: Vec<String>,
    skip_pinyin: bool,
    skip_romanization: bool,
) -> Vec<String> {
    if !skip_pinyin && !skip_romanization {
        return blocks;
    }
    static BR: OnceLock<Regex> = OnceLock::new();
    static OPEN: OnceLock<Regex> = OnceLock::new();
    static CLOSE: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    for block in blocks {
        let inner = re(&OPEN, r"(?i)^<p>").replace(&block, "");
        let inner = re(&CLOSE, r"(?i)</p>$").replace(&inner, "");
        let lines: Vec<String> = re(&BR, r"(?i)<br\s*/?>\n?")
            .split(&inner)
            .map(|l| l.trim().to_string())
            .filter(|line| {
                let raw = html_unescape(line);
                !((skip_pinyin && looks_like_pinyin_line(&raw))
                    || (skip_romanization && looks_like_romanization_line(&raw)))
            })
            .filter(|l| !l.is_empty())
            .collect();
        if !lines.is_empty() {
            out.push(format!("<p>{}</p>", lines.join("<br>\n")));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Dedupe (difflib.SequenceMatcher.ratio port)

/// `difflib.SequenceMatcher(None, a, b).ratio()` (with the default `autojunk`).
pub fn similarity_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    let matches = matching_total(&a, &b);
    2.0 * matches as f64 / total as f64
}

fn matching_total(a: &[char], b: &[char]) -> usize {
    // b2j with autojunk popularity filter
    let n = b.len();
    let mut b2j: HashMap<char, Vec<usize>> = HashMap::new();
    for (j, &c) in b.iter().enumerate() {
        b2j.entry(c).or_default().push(j);
    }
    if n >= 200 {
        let ntest = n / 100 + 1;
        b2j.retain(|_, v| v.len() <= ntest);
    }

    let longest = |alo: usize, ahi: usize, blo: usize, bhi: usize| -> (usize, usize, usize) {
        let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0usize);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for (i, ac) in a.iter().enumerate().take(ahi).skip(alo) {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(js) = b2j.get(ac) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = j2len.get(&j.wrapping_sub(1)).copied().unwrap_or(0) + 1;
                    newj2len.insert(j, k);
                    if k > bestsize {
                        besti = i + 1 - k;
                        bestj = j + 1 - k;
                        bestsize = k;
                    }
                }
            }
            j2len = newj2len;
        }
        while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
            besti -= 1;
            bestj -= 1;
            bestsize += 1;
        }
        while besti + bestsize < ahi
            && bestj + bestsize < bhi
            && a[besti + bestsize] == b[bestj + bestsize]
        {
            bestsize += 1;
        }
        (besti, bestj, bestsize)
    };

    let mut total = 0;
    let mut queue = vec![(0usize, a.len(), 0usize, b.len())];
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest(alo, ahi, blo, bhi);
        if k > 0 {
            total += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    total
}

/// `_similar`: 0 when the lengths differ by more than half, else the difflib ratio.
pub fn similar(a: &str, b: &str) -> f64 {
    let (la, lb) = (a.chars().count(), b.chars().count());
    if la.abs_diff(lb) as f64 / la.max(lb).max(1) as f64 > 0.5 {
        return 0.0;
    }
    similarity_ratio(a, b)
}

/// `dedupe_blocks`: drop a long block that is nearly identical to one of the last five kept.
pub fn dedupe_blocks(blocks: &[String], min_len: usize, threshold: f32) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for block in blocks {
        if block.chars().count() < min_len {
            result.push(block.clone());
            continue;
        }
        let start = result.len().saturating_sub(5);
        let dup = result[start..].iter().any(|prev| {
            prev.chars().count() >= min_len && similar(block, prev) >= threshold as f64
        });
        if !dup {
            result.push(block.clone());
        }
    }
    result
}

// ---------------------------------------------------------------------------------------------
// Cleanup rules

/// Translate a Python `re.sub` replacement (`\1`, `\g<1>`, `\g<name>`, `\n`, `\\`) into the
/// `$`-style replacement used by `fancy_regex::Captures::expand`.
pub fn python_replacement_to_dollar(rep: &str) -> String {
    let chars: Vec<char> = rep.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '$' {
            out.push_str("$$");
        } else if c == '\\' && i + 1 < chars.len() {
            let n = chars[i + 1];
            match n {
                '0'..='9' => {
                    let mut j = i + 1;
                    let mut num = String::new();
                    while j < chars.len() && chars[j].is_ascii_digit() && num.len() < 2 {
                        num.push(chars[j]);
                        j += 1;
                    }
                    out.push_str(&format!("${{{num}}}"));
                    i = j;
                    continue;
                }
                'g' if chars.get(i + 2) == Some(&'<') => {
                    if let Some(end) = chars[i + 3..].iter().position(|&x| x == '>') {
                        let name: String = chars[i + 3..i + 3 + end].iter().collect();
                        out.push_str(&format!("${{{name}}}"));
                        i += 3 + end + 1;
                        continue;
                    }
                    out.push('\\');
                }
                'n' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                't' => {
                    out.push('\t');
                    i += 2;
                    continue;
                }
                'r' => {
                    out.push('\r');
                    i += 2;
                    continue;
                }
                '\\' => {
                    out.push('\\');
                    i += 2;
                    continue;
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// A compiled enabled rule; rules with an invalid pattern are skipped (like `re.error`).
pub struct CompiledRule {
    re: fancy_regex::Regex,
    replacement: String,
}

impl CompiledRule {
    pub fn apply(&self, text: &str) -> String {
        let mut out = String::new();
        let mut last = 0;
        for caps in self.re.captures_iter(text) {
            let Ok(caps) = caps else {
                return text.to_string();
            };
            let m = caps.get(0).expect("group 0");
            out.push_str(&text[last..m.start()]);
            caps.expand(&self.replacement, &mut out);
            last = m.end();
        }
        out.push_str(&text[last..]);
        out
    }
}

pub fn compile_rules(rules: &[CleanupRule]) -> Vec<CompiledRule> {
    rules
        .iter()
        .filter(|r| r.enabled && !r.pattern.is_empty())
        .filter_map(|r| {
            fancy_regex::Regex::new(&r.pattern)
                .ok()
                .map(|re| CompiledRule {
                    re,
                    replacement: python_replacement_to_dollar(&r.replacement),
                })
        })
        .collect()
}

/// Apply cleanup rules to one piece of text.
pub fn apply_rules_to_text(text: &str, rules: &[CompiledRule]) -> String {
    rules.iter().fold(text.to_string(), |acc, r| r.apply(&acc))
}

/// `_apply_cleanup`: each rule's regex on the inside of every `<p>` block; blocks left empty
/// are dropped.
pub fn apply_cleanup(blocks: Vec<String>, rules: &[CleanupRule]) -> Vec<String> {
    let compiled = compile_rules(rules);
    if compiled.is_empty() {
        return blocks;
    }
    static OPEN: OnceLock<Regex> = OnceLock::new();
    static CLOSE: OnceLock<Regex> = OnceLock::new();
    blocks
        .into_iter()
        .filter_map(|block| {
            let inner = re(&OPEN, r"(?i)^<p>").replace(&block, "");
            let inner = re(&CLOSE, r"(?i)</p>$").replace(&inner, "");
            let inner = apply_rules_to_text(&inner, &compiled);
            if inner.trim().is_empty() {
                None
            } else {
                Some(format!("<p>{inner}</p>"))
            }
        })
        .collect()
}

/// `_parse_blocks_from_html`: the `<p>...</p>` blocks of an HTML string.
pub fn parse_blocks_from_html(html: &str) -> Vec<String> {
    static P: OnceLock<Regex> = OnceLock::new();
    re(&P, r"(?is)<p>.*?</p>")
        .find_iter(html)
        .map(|m| m.as_str().to_string())
        .collect()
}

/// Blocks of a finished result file (html, txt, md or json).
pub fn read_result_blocks(path: &Path) -> anyhow::Result<Vec<String>> {
    let text = std::fs::read_to_string(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Ok(match ext.as_str() {
        "html" | "htm" | "xhtml" => parse_blocks_from_html(&text),
        "json" => {
            let v: serde_json::Value = serde_json::from_str(&text)?;
            text_to_blocks(
                v.get("blocks").and_then(|b| b.as_str()).unwrap_or(""),
                false,
                false,
            )
        }
        _ => text_to_blocks(&text, false, false),
    })
}

// ---------------------------------------------------------------------------------------------
// EPUB

fn xml_escape(text: &str) -> String {
    html_escape(text).replace('"', "&quot;")
}

/// Make a `<p>` block well-formed XHTML (void `<br>`, stray `&`).
fn to_xhtml(block: &str) -> String {
    static BR: OnceLock<Regex> = OnceLock::new();
    static AMP: OnceLock<Regex> = OnceLock::new();
    let s = re(&BR, r"(?i)<br\s*/?>").replace_all(block, "<br/>");
    re(&AMP, r"&([^a-zA-Z#]|$)|&([a-zA-Z0-9]+)([^;a-zA-Z0-9]|$)|&(#[0-9]+|#x[0-9a-fA-F]+)([^;0-9a-fA-F]|$)")
        .replace_all(&s, |c: &regex::Captures| {
            if let Some(m) = c.get(1) {
                format!("&amp;{}", m.as_str())
            } else if let Some(name) = c.get(2) {
                format!("&amp;{}{}", name.as_str(), &c[3])
            } else {
                format!("&amp;{}{}", &c[4], &c[5])
            }
        })
        .into_owned()
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    // Howard Hinnant's algorithm
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `CCYY-MM-DDThh:mm:ssZ` for the current time (UTC).
fn utc_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// A name-derived UUID (deterministic: the same job rebuilds the same book id).
fn uuid_from(seed: &str) -> String {
    let d = Sha256::digest(seed.as_bytes());
    let h = hex_lower(&d[..16]);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The result files of a job in natural order: html, else txt/md/json.
pub fn result_files(results_dir: &Path) -> Vec<PathBuf> {
    for exts in [&["html"][..], &["txt", "md", "json"][..]] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(results_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| exts.contains(&e.to_ascii_lowercase().as_str()))
                        .unwrap_or(false)
            })
            .collect();
        if !files.is_empty() {
            files.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
            return files;
        }
    }
    Vec::new()
}

/// Combine the job's result files into `<results_dir>/<job_name>.epub`.
pub fn export_epub(results_dir: &Path, job_name: &str) -> anyhow::Result<PathBuf> {
    export_epub_with_language(results_dir, job_name, "en")
}

/// [`export_epub`] with a `dc:language` code.
pub fn export_epub_with_language(
    results_dir: &Path,
    job_name: &str,
    language: &str,
) -> anyhow::Result<PathBuf> {
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;

    let files = result_files(results_dir);
    if files.is_empty() {
        anyhow::bail!("No result files found in {}", results_dir.display());
    }
    let title = if job_name.trim().is_empty() {
        "ocrrr"
    } else {
        job_name
    };
    let epub_path = results_dir.join(format!("{title}.epub"));

    struct Chapter {
        id: String,
        href: String,
        title: String,
        body: String,
    }
    let mut chapters = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("chapter")
            .to_string();
        let blocks = read_result_blocks(file).unwrap_or_default();
        let body: String = blocks
            .iter()
            .map(|b| format!("    {}\n", to_xhtml(b)))
            .collect();
        chapters.push(Chapter {
            id: format!("ch{:04}", i + 1),
            href: format!("chapters/ch{:04}.xhtml", i + 1),
            title: stem,
            body,
        });
    }

    let book_id = format!(
        "urn:uuid:{}",
        uuid_from(&format!("{title}|{}", chapters.len()))
    );
    let lang = xml_escape(language);

    let tmp = epub_path.with_extension("epub.tmp");
    let file = std::fs::File::create(&tmp)?;
    let mut zip = zip::ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles>\n    <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n  </rootfiles>\n</container>\n",
    )?;

    let mut manifest = String::from("    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    let mut spine = String::new();
    for c in &chapters {
        manifest.push_str(&format!(
            "    <item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
            c.id, c.href
        ));
        spine.push_str(&format!("    <itemref idref=\"{}\"/>\n", c.id));
    }
    let opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\" xml:lang=\"{lang}\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:identifier id=\"book-id\">{}</dc:identifier>\n    <dc:title>{}</dc:title>\n    <dc:language>{lang}</dc:language>\n    <dc:creator>ocrrr</dc:creator>\n    <meta property=\"dcterms:modified\">{}</meta>\n  </metadata>\n  <manifest>\n{manifest}  </manifest>\n  <spine>\n    <itemref idref=\"nav\"/>\n{spine}  </spine>\n</package>\n",
        xml_escape(&book_id),
        xml_escape(title),
        utc_timestamp()
    );
    zip.start_file("OEBPS/content.opf", deflated)?;
    zip.write_all(opf.as_bytes())?;

    let mut toc = String::new();
    for c in &chapters {
        toc.push_str(&format!(
            "      <li><a href=\"{}\">{}</a></li>\n",
            c.href,
            xml_escape(&c.title)
        ));
    }
    let nav = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{lang}\" lang=\"{lang}\">\n<head>\n  <meta charset=\"UTF-8\"/>\n  <title>{}</title>\n</head>\n<body>\n  <nav epub:type=\"toc\" id=\"toc\">\n    <h1>{}</h1>\n    <ol>\n{toc}    </ol>\n  </nav>\n</body>\n</html>\n",
        xml_escape(title),
        xml_escape(title)
    );
    zip.start_file("OEBPS/nav.xhtml", deflated)?;
    zip.write_all(nav.as_bytes())?;

    for c in &chapters {
        let doc = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xml:lang=\"{lang}\" lang=\"{lang}\">\n<head>\n  <meta charset=\"UTF-8\"/>\n  <title>{t}</title>\n</head>\n<body>\n  <h1>{t}</h1>\n{}</body>\n</html>\n",
            c.body,
            t = xml_escape(&c.title)
        );
        zip.start_file(format!("OEBPS/{}", c.href), deflated)?;
        zip.write_all(doc.as_bytes())?;
    }
    zip.finish()?;
    std::fs::rename(&tmp, &epub_path)?;
    Ok(epub_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn p(s: &str) -> String {
        format!("<p>{s}</p>")
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["p10.png", "p2.png", "P1.png", "p02b.png", "a.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a.png", "P1.png", "p2.png", "p02b.png", "p10.png"]);
    }

    #[test]
    fn escape_and_plain_text() {
        assert_eq!(html_escape("a & <b>"), "a &amp; &lt;b&gt;");
        let blocks = [p("one<br>\ntwo &amp; &lt;x&gt;"), p("three")];
        // like the Python: `<br>` becomes a newline and the newline after it is kept
        assert_eq!(blocks_to_plain_text(&blocks), "one\n\ntwo & <x>\n\nthree");
    }

    #[test]
    fn text_blocks_follow_python() {
        let b = text_to_blocks("line one\nline <two>\n\n\npara two\n", false, false);
        assert_eq!(
            b,
            vec!["<p>line one<br>\nline &lt;two&gt;</p>", "<p>para two</p>"]
        );
        assert!(text_to_blocks("  \n ", false, false).is_empty());
    }

    #[test]
    fn writers() {
        let blocks = vec![p("Hello & bye"), p("x")];
        let html = render_blocks(OutputFormat::Html, &blocks, "img_1", "m");
        assert!(html.starts_with(
            "<!DOCTYPE html>\n<html>\n<head>\n  <meta charset=\"UTF-8\">\n  <title>img_1</title>"
        ));
        assert!(html.contains("<body>\n<p>Hello & bye</p><p>x</p>\n</body>"));
        assert_eq!(
            render_blocks(OutputFormat::Txt, &blocks, "i", "m"),
            "Hello & bye\n\nx"
        );
        assert_eq!(
            render_blocks(OutputFormat::Md, &blocks, "i", "m"),
            "Hello & bye\n\nx"
        );
        let json = render_blocks(OutputFormat::Json, &blocks, "img_1", "auto");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["image"], "img_1");
        assert_eq!(v["model"], "auto");
        assert_eq!(v["blocks"], "Hello & bye\n\nx");
        assert!(json.contains("\n  \"image\""), "indent 2");
    }

    #[test]
    fn paragraph_blocks() {
        assert_eq!(
            paragraphs_to_blocks(&["a < b".into(), "  ".into(), "c".into()]),
            vec!["<p>a &lt; b</p>", "<p>c</p>"]
        );
    }

    #[test]
    fn difflib_ratio_known_values() {
        // values from CPython: SequenceMatcher(None, a, b).ratio()
        assert!((similarity_ratio("abcd", "bcde") - 0.75).abs() < 1e-9);
        assert!(
            (similarity_ratio("hello world", "hello there world") - 2.0 * 11.0 / 28.0).abs() < 1e-9
        );
        assert_eq!(similarity_ratio("", ""), 1.0);
        assert_eq!(similarity_ratio("abc", "xyz"), 0.0);
        assert!(
            (similarity_ratio(
                "private Thread currentThread;",
                "private volatile Thread currentThread;"
            ) - 58.0 / 67.0)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn dedupe_drops_near_duplicates_only_when_long() {
        let long = "The quick brown fox jumps over the lazy dog again and again.";
        let near = "The quick brown fox jumps over the lazy dog again and again!";
        let blocks = vec![
            p(long),
            p("short"),
            p(near),
            p("short"),
            p("Completely different sentence that is long enough to count."),
        ];
        let out = dedupe_blocks(&blocks, 30, 0.85);
        assert_eq!(out.len(), 4);
        assert_eq!(out[0], blocks[0]);
        assert_eq!(out[1], "<p>short</p>");
        assert_eq!(out[2], "<p>short</p>");
        // threshold 1.0 keeps the near duplicate
        assert_eq!(dedupe_blocks(&blocks, 30, 1.0).len(), 5);
        // only the last 5 kept blocks are compared
        let mut many = vec![p(long)];
        for i in 0..6 {
            many.push(p(&((b'a' + i as u8) as char).to_string().repeat(40)));
        }
        many.push(p(long));
        assert_eq!(dedupe_blocks(&many, 30, 0.85).len(), 8);
    }

    #[test]
    fn pinyin_and_romanization() {
        assert!(looks_like_pinyin_line("nǐ hǎo ma"));
        assert!(looks_like_pinyin_line("wo shi zhong guo ren"));
        assert!(!looks_like_pinyin_line("你好 nǐ hǎo"));
        assert!(!looks_like_pinyin_line("ni hao 3"));
        assert!(!looks_like_pinyin_line("Hello there"));
        assert!(looks_like_romanization_line("annyeonghaseyo seonsaengnim"));
        assert!(!looks_like_romanization_line("oneword"));
        assert!(!looks_like_romanization_line("你好 hello world"));
        assert!(!looks_like_romanization_line("room 101 is here"));
    }

    #[test]
    fn filter_blocks_drops_lines() {
        let blocks = vec![
            p("nǐ hǎo<br>\n你好"),
            p("wǒ shì xuésheng"),
            p("Plain English here"),
        ];
        let out = filter_blocks(blocks.clone(), true, false);
        assert_eq!(out, vec!["<p>你好</p>", "<p>Plain English here</p>"]);
        assert_eq!(filter_blocks(blocks.clone(), false, false), blocks);
    }

    #[test]
    fn cleanup_rules() {
        let blocks = vec![p("Hello  world"), p("WATERMARK"), p("a &amp; b")];
        let rules = vec![
            CleanupRule::new(r"\s{2,}", " "),
            CleanupRule::new("^WATERMARK$", ""),
            CleanupRule {
                pattern: "Hello".into(),
                replacement: "Bye".into(),
                enabled: false,
            },
            CleanupRule::new("(", "broken pattern is skipped"),
            CleanupRule::new(r"(a) &amp; (b)", r"\2 and \g<1> $5"),
        ];
        let out = apply_cleanup(blocks, &rules);
        assert_eq!(out, vec!["<p>Hello world</p>", "<p>b and a $5</p>"]);
    }

    #[test]
    fn cleanup_lookaround_and_backrefs() {
        let out = apply_cleanup(
            vec![p("foo123 bar456")],
            &[CleanupRule::new(r"(?<=[a-z])(?=\d)", "-")],
        );
        assert_eq!(out, vec!["<p>foo-123 bar-456</p>"]);
        assert_eq!(apply_cleanup(vec![p("x")], &[]), vec!["<p>x</p>"]);
    }

    #[test]
    fn rules_file_formats() {
        let r = parse_cleanup_rules(r#"[{"pattern":"a","replacement":"b"},{"pattern":"c","replacement":"","enabled":false}]"#).unwrap();
        assert_eq!(r.len(), 2);
        assert!(r[0].enabled && !r[1].enabled);
        let r = parse_cleanup_rules(r#"{"replacements":[["x","y"]]}"#).unwrap();
        assert_eq!(r, vec![CleanupRule::new("x", "y")]);
    }

    #[test]
    fn parse_html_blocks() {
        let html = "<html><body><p>a</p>\n<P>b\nc</P></body></html>";
        assert_eq!(
            parse_blocks_from_html(html),
            vec!["<p>a</p>", "<P>b\nc</P>"]
        );
    }

    fn read_zip(path: &Path) -> (Vec<String>, zip::ZipArchive<std::fs::File>) {
        let mut ar = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let names = (0..ar.len())
            .map(|i| ar.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        (names, ar)
    }

    #[test]
    fn epub_structure() {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("p10", "ten &amp; x"),
            ("p2", "two<br>\nlines"),
            ("p1", "one"),
        ] {
            std::fs::write(
                dir.path().join(format!("{name}.html")),
                blocks_to_html_document(&[p(body)], name),
            )
            .unwrap();
        }
        std::fs::write(dir.path().join("notes.txt"), "ignored when html exists").unwrap();
        let epub = export_epub(dir.path(), "My Job").unwrap();
        assert_eq!(epub.file_name().unwrap(), "My Job.epub");
        let (names, mut ar) = read_zip(&epub);
        assert_eq!(names[0], "mimetype");
        assert_eq!(
            ar.by_index(0).unwrap().compression(),
            zip::CompressionMethod::Stored
        );
        let mut mt = String::new();
        ar.by_name("mimetype")
            .unwrap()
            .read_to_string(&mut mt)
            .unwrap();
        assert_eq!(mt, "application/epub+zip");
        for n in [
            "META-INF/container.xml",
            "OEBPS/content.opf",
            "OEBPS/nav.xhtml",
            "OEBPS/chapters/ch0001.xhtml",
            "OEBPS/chapters/ch0003.xhtml",
        ] {
            assert!(names.iter().any(|x| x == n), "missing {n}: {names:?}");
        }
        assert!(!names.iter().any(|x| x.contains("ch0004")));
        let mut opf = String::new();
        ar.by_name("OEBPS/content.opf")
            .unwrap()
            .read_to_string(&mut opf)
            .unwrap();
        assert!(
            opf.contains("version=\"3.0\"")
                && opf.contains("properties=\"nav\"")
                && opf.contains("<dc:title>My Job</dc:title>")
        );
        assert!(opf.contains("dcterms:modified"));
        let mut nav = String::new();
        ar.by_name("OEBPS/nav.xhtml")
            .unwrap()
            .read_to_string(&mut nav)
            .unwrap();
        let (a, b, c) = (
            nav.find(">p1<").unwrap(),
            nav.find(">p2<").unwrap(),
            nav.find(">p10<").unwrap(),
        );
        assert!(a < b && b < c, "natural order in nav");
        let mut ch2 = String::new();
        ar.by_name("OEBPS/chapters/ch0002.xhtml")
            .unwrap()
            .read_to_string(&mut ch2)
            .unwrap();
        assert!(
            ch2.contains("<h1>p2</h1>") && ch2.contains("two<br/>"),
            "{ch2}"
        );
    }

    #[test]
    fn epub_without_results_errors() {
        let dir = tempfile::tempdir().unwrap();
        assert!(export_epub(dir.path(), "x").is_err());
    }

    #[test]
    fn xhtml_fixes_ampersands() {
        assert_eq!(
            to_xhtml("<p>a & b &amp; c &copy; d&e</p>"),
            "<p>a &amp; b &amp; c &copy; d&amp;e</p>"
        );
    }

    #[test]
    fn timestamp_shape() {
        let t = utc_timestamp();
        assert_eq!(t.len(), 20);
        assert!(t.ends_with('Z'));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_000), (2022, 1, 8));
    }
}
