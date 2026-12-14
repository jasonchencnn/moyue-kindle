// SPDX-License-Identifier: AGPL-3.0-or-later
//! Pinyin to single-character lookup and pinyin initials matching.
//!
//! Based on pinyin mapping from rime-pinyin-simp / KOReader (Apache-2.0).

use super::opencc_data::to_simplified_str;
use super::pinyin_data::{CHAR_ENTRIES, SYLLABLES};

/// Chinese pinyin input scheme: full pinyin or mainstream double pinyin (Shuangpin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PinyinScheme {
    #[default]
    Full,
    Xiaohe,
    Ziranma,
}

impl PinyinScheme {
    /// Short Chinese label for the keyboard mode bar.
    pub fn label(self) -> &'static str {
        match self {
            PinyinScheme::Full => "全拼",
            PinyinScheme::Xiaohe => "小鹤",
            PinyinScheme::Ziranma => "自然",
        }
    }

    /// Cycles Full -> Xiaohe -> Ziranma -> Full.
    pub fn next(self) -> Self {
        match self {
            PinyinScheme::Full => PinyinScheme::Xiaohe,
            PinyinScheme::Xiaohe => PinyinScheme::Ziranma,
            PinyinScheme::Ziranma => PinyinScheme::Full,
        }
    }
}

/// Maps the first key of a Shuangpin pair to its initial consonant (both Xiaohe and Ziranma).
fn shuangpin_initial(key: char) -> Option<&'static str> {
    match key {
        'v' => Some("zh"),
        'i' => Some("ch"),
        'u' => Some("sh"),
        'b' => Some("b"),
        'p' => Some("p"),
        'm' => Some("m"),
        'f' => Some("f"),
        'd' => Some("d"),
        't' => Some("t"),
        'n' => Some("n"),
        'l' => Some("l"),
        'g' => Some("g"),
        'k' => Some("k"),
        'h' => Some("h"),
        'j' => Some("j"),
        'q' => Some("q"),
        'x' => Some("x"),
        'r' => Some("r"),
        'z' => Some("z"),
        'c' => Some("c"),
        's' => Some("s"),
        'y' => Some("y"),
        'w' => Some("w"),
        _ => None,
    }
}

/// Maps the second key of a Xiaohe Shuangpin pair to possible finals.
fn xiaohe_finals(key: char) -> &'static [&'static str] {
    match key {
        'a' => &["a"],
        'b' => &["in"],
        'c' => &["ao"],
        'd' => &["ai"],
        'e' => &["e"],
        'f' => &["en"],
        'g' => &["eng"],
        'h' => &["ang"],
        'i' => &["i"],
        'j' => &["an"],
        'k' => &["ing", "uai"],
        'l' => &["iang", "uang"],
        'm' => &["ian"],
        'n' => &["iao"],
        'o' => &["o", "uo"],
        'p' => &["ie"],
        'q' => &["iu"],
        'r' => &["uan"],
        's' => &["ong", "iong"],
        't' => &["ue", "ve"],
        'u' => &["u"],
        'v' => &["ui", "v"],
        'w' => &["ei"],
        'x' => &["ia", "ua"],
        'y' => &["un"],
        'z' => &["ou"],
        _ => &[],
    }
}

/// Maps the second key of a Ziranma Shuangpin pair to possible finals.
fn ziranma_finals(key: char) -> &'static [&'static str] {
    match key {
        'a' => &["a"],
        'b' => &["ou"],
        'c' => &["iao"],
        'd' => &["iang", "uang"],
        'e' => &["e"],
        'f' => &["en"],
        'g' => &["eng"],
        'h' => &["ang"],
        'i' => &["i"],
        'j' => &["an"],
        'k' => &["ao"],
        'l' => &["ai"],
        'm' => &["ian"],
        'n' => &["in"],
        'o' => &["o", "uo"],
        'p' => &["un"],
        'q' => &["iu"],
        'r' => &["uan", "er"],
        's' => &["ong", "iong"],
        't' => &["ue", "ve"],
        'u' => &["u"],
        'v' => &["ui", "v"],
        'w' => &["ia", "ua"],
        'x' => &["ie"],
        'y' => &["ing", "uai"],
        'z' => &["ei"],
        _ => &[],
    }
}

/// Expands a 2-key Shuangpin code into all valid pinyin syllables in `SYLLABLES`.
pub fn expand_shuangpin(code: &str, scheme: PinyinScheme) -> Vec<String> {
    let q = code.trim().to_ascii_lowercase();
    if q.is_empty() || scheme == PinyinScheme::Full {
        return if q.is_empty() { Vec::new() } else { vec![q] };
    }

    let chars: Vec<char> = q.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        let mut out = Vec::new();
        // Single-key zero-initial syllables (a, e, o)
        if matches!(c, 'a' | 'e' | 'o') {
            out.push(c.to_string());
        }
        return out;
    }

    if chars.len() != 2 {
        return Vec::new();
    }

    let (k1, k2) = (chars[0], chars[1]);
    let mut out = Vec::new();
    let mut push_if_valid = |syl: String| {
        if lookup(&syl).is_some() && !out.contains(&syl) {
            out.push(syl);
        }
    };

    // Zero-initial syllables:
    // Both Xiaohe and Ziranma accept standard 2-letter zero-initial forms (ai, an, ao, ei, en, er, ou)
    // and doubled vowels (aa -> a, ee -> e, oo -> o) plus ah -> ang, eg -> eng.
    if matches!(k1, 'a' | 'e' | 'o') {
        match (k1, k2) {
            ('a', 'a') => push_if_valid("a".to_string()),
            ('a', 'h') => push_if_valid("ang".to_string()),
            ('e', 'e') => push_if_valid("e".to_string()),
            ('e', 'g') => push_if_valid("eng".to_string()),
            ('o', 'o') => push_if_valid("o".to_string()),
            _ => {
                let direct = format!("{k1}{k2}");
                push_if_valid(direct);
            }
        }
        // Ziranma also allows 'o' as a universal zero-initial prefix (e.g. ol -> ai, oh -> ang).
        if scheme == PinyinScheme::Ziranma && k1 == 'o' {
            for &fin in ziranma_finals(k2) {
                push_if_valid(fin.to_string());
            }
        }
    }

    // Consonant initial + final
    if let Some(init) = shuangpin_initial(k1) {
        let finals = match scheme {
            PinyinScheme::Xiaohe => xiaohe_finals(k2),
            PinyinScheme::Ziranma => ziranma_finals(k2),
            PinyinScheme::Full => &[],
        };
        for &fin in finals {
            let syl = format!("{init}{fin}");
            push_if_valid(syl);
        }
    }

    out
}

/// High-frequency Chinese phrase dictionary: `(space_separated_pinyin, phrase)`.
///
/// Ordered by frequency so common greetings, book titles, and search terms
/// appear first in both Full Pinyin and Shuangpin (Xiaohe / Ziranma) modes.
const PHRASE_DICT: &[(&str, &str)] = &[
    // Greetings & daily high-frequency
    ("ni hao", "你好"),
    ("ni men", "你们"),
    ("ni de", "你的"),
    ("wo men", "我们"),
    ("wo de", "我的"),
    ("ta men", "他们"),
    ("xie xie", "谢谢"),
    ("zai jian", "再见"),
    ("dui bu qi", "对不起"),
    ("mei guan xi", "没关系"),
    ("qing wen", "请问"),
    ("bu ke qi", "不客气"),
    ("zao shang hao", "早上好"),
    ("wan shang hao", "晚上好"),
    ("wan an", "晚安"),
    ("hao de", "好的"),
    ("hao kan", "好看"),
    ("ke yi", "可以"),
    ("ke neng", "可能"),
    ("bu shi", "不是"),
    ("bu neng", "不能"),
    ("bu yao", "不要"),
    ("mei you", "没有"),
    ("shen me", "什么"),
    ("wei shen me", "为什么"),
    ("zen me", "怎么"),
    ("zen me yang", "怎么样"),
    ("yin wei", "因为"),
    ("suo yi", "所以"),
    ("ru guo", "如果"),
    ("dan shi", "但是"),
    ("yi jing", "已经"),
    ("xian zai", "现在"),
    ("jin tian", "今天"),
    ("ming tian", "明天"),
    ("zuo tian", "昨天"),
    ("yi ge", "一个"),
    ("yi qi", "一起"),
    ("yi zhi", "一直"),
    ("yi ding", "一定"),
    ("yi yang", "一样"),
    ("fei chang", "非常"),
    ("xi huan", "喜欢"),
    ("zhi dao", "知道"),
    ("ming bai", "明白"),
    ("jue de", "觉得"),
    ("xi wang", "希望"),
    ("gan xie", "感谢"),
    ("kai shi", "开始"),
    ("jie shu", "结束"),
    ("wan cheng", "完成"),
    ("xu yao", "需要"),
    ("wen ti", "问题"),
    ("fang fa", "方法"),
    ("jie guo", "结果"),
    ("zhong yao", "重要"),
    ("jian dan", "简单"),
    ("kuai le", "快乐"),
    ("an jing", "安静"),
    ("an quan", "安全"),
    ("zi you", "自由"),
    ("zi ran", "自然"),
    ("zi ji", "自己"),
    ("peng you", "朋友"),
    ("jia ting", "家庭"),
    ("lao shi", "老师"),
    ("xue sheng", "学生"),
    ("xue xi", "学习"),
    ("gong zuo", "工作"),
    ("sheng huo", "生活"),
    ("sheng ming", "生命"),
    ("ren sheng", "人生"),
    ("ren lei", "人类"),
    ("ren min", "人民"),
    ("shi jian", "时间"),
    ("shi dai", "时代"),
    ("shi hou", "时候"),
    ("di fang", "地方"),
    ("cheng shi", "城市"),
    ("guo jia", "国家"),
    ("guo ji", "国际"),
    ("zhong guo", "中国"),
    ("zhong wen", "中文"),
    ("zhong hua", "中华"),
    ("zhong xin", "中心"),
    ("shi jie", "世界"),
    ("shi ji", "史记"),
    ("li shi", "历史"),
    ("wen xue", "文学"),
    ("wen hua", "文化"),
    ("wen ming", "文明"),
    ("wen zhang", "文章"),
    ("wen zi", "文字"),
    ("xiao shuo", "小说"),
    ("gu shi", "故事"),
    ("ke xue", "科学"),
    ("ke ji", "科技"),
    ("ke huan", "科幻"),
    ("ke pu", "科普"),
    ("zhe xue", "哲学"),
    ("xin li", "心理"),
    ("xin li xue", "心理学"),
    ("jing ji", "经济"),
    ("jing ji xue", "经济学"),
    ("she hui", "社会"),
    ("zheng zhi", "政治"),
    ("si xiang", "思想"),
    ("si kao", "思考"),
    ("zhi shi", "知识"),
    ("li lun", "理论"),
    ("jing dian", "经典"),
    ("jing shen", "精神"),
    ("yi shu", "艺术"),
    ("yin yue", "音乐"),
    ("dian ying", "电影"),
    ("lv xing", "旅行"),
    ("feng jing", "风景"),
    ("tian qi", "天气"),
    ("tai yang", "太阳"),
    ("yue liang", "月亮"),
    ("xing kong", "星空"),
    // Books, reading & Moyue / Kindle domain
    ("mo yue", "墨阅"),
    ("mo shui ping", "墨水屏"),
    ("mo shui", "墨水"),
    ("yue du", "阅读"),
    ("yue du qi", "阅读器"),
    ("shu ji", "书籍"),
    ("shu jia", "书架"),
    ("shu qian", "书签"),
    ("shu dan", "书单"),
    ("shu ping", "书评"),
    ("shu dian", "书店"),
    ("shu ming", "书名"),
    ("shu yuan", "书源"),
    ("dian zi shu", "电子书"),
    ("mu lu", "目录"),
    ("zhang jie", "章节"),
    ("zi ti", "字体"),
    ("zi hao", "字号"),
    ("bi ji", "笔记"),
    ("fan yi", "翻译"),
    ("fan ye", "翻页"),
    ("shua xin", "刷新"),
    ("tong bu", "同步"),
    ("xia zai", "下载"),
    ("shang chuan", "上传"),
    ("sou suo", "搜索"),
    ("cha zhao", "查找"),
    ("deng lu", "登录"),
    ("zhu ce", "注册"),
    ("mi ma", "密码"),
    ("zhang hao", "账号"),
    ("you xiang", "邮箱"),
    ("she zhi", "设置"),
    ("wang luo", "网络"),
    ("dai li", "代理"),
    ("lan ya", "蓝牙"),
    ("xi tong", "系统"),
    ("gong neng", "功能"),
    ("shuang pin", "双拼"),
    ("quan pin", "全拼"),
    ("xiao he", "小鹤"),
    ("zi ran ma", "自然码"),
    ("shu ru fa", "输入法"),
    ("lian xiang", "联想"),
    ("jian ti", "简体"),
    ("fan ti", "繁体"),
    // Classic & popular book titles
    ("san ti", "三体"),
    ("hong lou meng", "红楼梦"),
    ("hong lou", "红楼"),
    ("xi you ji", "西游记"),
    ("shui hu zhuan", "水浒传"),
    ("san guo yan yi", "三国演义"),
    ("san guo", "三国"),
    ("huo zhe", "活着"),
    ("bai nian", "百年"),
    ("bai nian gu du", "百年孤独"),
    ("jian shi", "简史"),
    ("ren lei jian shi", "人类简史"),
    ("shi jian jian shi", "时间简史"),
    ("wei cheng", "围城"),
    ("ping fan de shi jie", "平凡的世界"),
    ("bai lu yuan", "白鹿原"),
    ("xiao wang zi", "小王子"),
    ("zhui feng zheng de ren", "追风筝的人"),
    ("jie you za huo dian", "解忧杂货店"),
    ("bai ye xing", "白夜行"),
    ("sha qiu", "沙丘"),
    ("yin he di guo", "银河帝国"),
    ("ji di", "基地"),
    ("ha li bo te", "哈利波特"),
    ("mo jie", "魔戒"),
    ("fu er mo si", "福尔摩斯"),
    ("lun yu", "论语"),
    ("dao de jing", "道德经"),
    ("zhuang zi", "庄子"),
    ("sun zi bing fa", "孙子兵法"),
    ("zi zhi tong jian", "资治通鉴"),
    ("ming chao na xie shi", "明朝那些事"),
    ("wan li shi wu nian", "万历十五年"),
    ("xiang tu zhong guo", "乡土中国"),
    ("wu si", "五四"),
    ("lu xun", "鲁迅"),
    ("yu hua", "余华"),
    ("liu ci xin", "刘慈欣"),
    ("jin yong", "金庸"),
    ("gu long", "古龙"),
    ("dong ye gui wu", "东野圭吾"),
    ("cun shang chun shu", "村上春树"),
];

/// Checks whether `prefix` is a valid prefix of any syllable in `SYLLABLES`.
fn has_syllable_prefix(prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let idx = match SYLLABLES.binary_search_by_key(&prefix, |(k, _)| *k) {
        Ok(i) => i,
        Err(i) => i,
    };
    SYLLABLES
        .get(idx)
        .map(|(syl, _)| syl.starts_with(prefix))
        .unwrap_or(false)
}

/// Segments a continuous full-pinyin string (e.g. `"nihao"`, `"hongloumeng"`) into
/// a sequence of valid syllables (with the last segment allowed to be a syllable prefix).
///
/// Uses recursive backtracking with longest-match preference so ambiguous boundaries
/// like `"xian"` vs `"xi'an"` or `"fangan"` (`fang'an` vs `fan'gan`) always find a valid split.
pub fn segment_full_pinyin(input: &str) -> Vec<String> {
    fn dfs<'a>(rem: &'a str, acc: &mut Vec<&'a str>) -> bool {
        if rem.is_empty() {
            return true;
        }
        let max_len = rem.len().min(6);
        // Prefer longest exact syllable match first.
        for len in (1..=max_len).rev() {
            let chunk = &rem[..len];
            if lookup(chunk).is_some() {
                acc.push(chunk);
                if dfs(&rem[len..], acc) {
                    return true;
                }
                acc.pop();
            }
        }
        // If no exact syllable completes the string, allow the final chunk to be a valid prefix.
        if rem.len() <= 6 && has_syllable_prefix(rem) {
            acc.push(rem);
            return true;
        }
        false
    }

    let q = input.trim().to_ascii_lowercase();
    if q.is_empty() || !q.is_ascii() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    if dfs(&q, &mut parts) {
        parts.into_iter().map(|s| s.to_string()).collect()
    } else {
        Vec::new()
    }
}

/// Retrieves phrase and single-character candidates for a query under the given pinyin scheme.
///
/// Supports:
/// - Full Pinyin single syllable (`"hong"` -> `["红", ...]`) and multi-syllable phrases
///   (`"nihao"` -> `["你好", ...]`, `"hongloumeng"` -> `["红楼梦", ...]`).
/// - Shuangpin (`Xiaohe` / `Ziranma`) 1-key, 2-key single-char (`"ul"` -> `"双"`),
///   and 4/6/8-key multi-syllable phrases (`"nihc"` / `"nihk"` -> `["你好", ...]`).
pub fn candidates_for_scheme(query: &str, scheme: PinyinScheme) -> Vec<String> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }

    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && seen.insert(s.clone()) {
            out.push(s);
        }
    };

    if scheme == PinyinScheme::Full {
        // 1. Exact phrase matches from PHRASE_DICT (e.g. "nihao" -> "你好")
        for &(py, phrase) in PHRASE_DICT {
            let joined = py.replace(' ', "");
            if joined == q {
                push_unique(phrase.to_string());
            }
        }

        // 2. Single-syllable exact or prefix match
        let single_cands = candidates(&q);
        if !single_cands.is_empty() {
            for ch in single_cands {
                push_unique(ch.to_string());
            }
            if q.len() >= 2 {
                for &(py, phrase) in PHRASE_DICT {
                    let joined = py.replace(' ', "");
                    if joined.len() > q.len() && joined.starts_with(&q) {
                        push_unique(phrase.to_string());
                    }
                }
            }
            return out;
        }

        // 3. Multi-syllable full pinyin (e.g. "nihao", "hongloumeng", "zhongguo")
        // Prefix phrase matches (e.g. "honglou" -> "红楼梦")
        for &(py, phrase) in PHRASE_DICT {
            let joined = py.replace(' ', "");
            if joined.starts_with(&q) {
                push_unique(phrase.to_string());
            }
        }

        // Segment into syllables for fallback synthesis + first-syllable chars
        let segs = segment_full_pinyin(&q);
        if segs.len() >= 2 {
            // Synthesize a top-1 combined phrase so arbitrary multi-syllable input never returns empty
            let mut combined = String::new();
            let mut all_matched = true;
            for seg in &segs {
                if let Some(ch) = candidates(seg).into_iter().next() {
                    combined.push(ch);
                } else {
                    all_matched = false;
                    break;
                }
            }
            if all_matched && !combined.is_empty() {
                push_unique(combined);
            }
            // Append first-syllable single-char candidates for manual composition
            for ch in candidates(&segs[0]) {
                push_unique(ch.to_string());
            }
        }
        return out;
    }

    // Shuangpin (Xiaohe / Ziranma)
    let chars: Vec<char> = q.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        if let Some(init) = shuangpin_initial(c) {
            for ch in candidates(init) {
                push_unique(ch.to_string());
            }
        } else if matches!(c, 'a' | 'e' | 'o') {
            for ch in candidates(&c.to_string()) {
                push_unique(ch.to_string());
            }
        }
        return out;
    }

    if chars.len() == 2 {
        for syl in expand_shuangpin(&q, scheme) {
            if let Some(cands) = lookup(&syl) {
                for ch in cands.chars() {
                    push_unique(ch.to_string());
                }
            }
        }
        return out;
    }

    // Multi-syllable Shuangpin (3+ keys: every 2 keys = 1 syllable, optional trailing 1-key initial)
    let mut syllable_sets: Vec<Vec<String>> = Vec::new();
    let mut i = 0;
    while i + 1 < chars.len() {
        let pair: String = chars[i..i + 2].iter().collect();
        let expanded = expand_shuangpin(&pair, scheme);
        if expanded.is_empty() {
            break;
        }
        syllable_sets.push(expanded);
        i += 2;
    }
    let trailing_key: Option<char> = if i < chars.len() {
        Some(chars[i])
    } else {
        None
    };

    if !syllable_sets.is_empty() {
        // Match PHRASE_DICT entries against the expanded syllable sets
        let trailing_init = trailing_key.and_then(shuangpin_initial);
        for &(py, phrase) in PHRASE_DICT {
            let py_syls: Vec<&str> = py.split(' ').collect();
            let required_len = syllable_sets.len() + usize::from(trailing_key.is_some());
            if py_syls.len() < required_len {
                continue;
            }
            let exact_prefix = syllable_sets
                .iter()
                .enumerate()
                .all(|(idx, set)| set.iter().any(|s| s == py_syls[idx]));
            if !exact_prefix {
                continue;
            }
            if let Some(tk) = trailing_key {
                let next_syl = py_syls[syllable_sets.len()];
                let trailing_ok = if let Some(init) = trailing_init {
                    next_syl.starts_with(init)
                } else {
                    next_syl.starts_with(tk)
                };
                if !trailing_ok {
                    continue;
                }
            }
            if py_syls.len() == required_len {
                push_unique(phrase.to_string());
            }
        }

        // Also include longer prefix phrase matches
        for &(py, phrase) in PHRASE_DICT {
            let py_syls: Vec<&str> = py.split(' ').collect();
            let required_len = syllable_sets.len() + usize::from(trailing_key.is_some());
            if py_syls.len() <= required_len {
                continue;
            }
            let exact_prefix = syllable_sets
                .iter()
                .enumerate()
                .all(|(idx, set)| set.iter().any(|s| s == py_syls[idx]));
            if !exact_prefix {
                continue;
            }
            if let Some(tk) = trailing_key {
                let next_syl = py_syls[syllable_sets.len()];
                let trailing_ok = if let Some(init) = trailing_init {
                    next_syl.starts_with(init)
                } else {
                    next_syl.starts_with(tk)
                };
                if !trailing_ok {
                    continue;
                }
            }
            push_unique(phrase.to_string());
        }

        // Synthesize fallback combined phrase from top-1 char of each complete 2-key syllable
        if syllable_sets.len() >= 2 {
            let mut combined = String::new();
            let mut all_ok = true;
            for set in &syllable_sets {
                if let Some(ch) = set
                    .first()
                    .and_then(|s| lookup(s))
                    .and_then(|cands| cands.chars().next())
                {
                    combined.push(ch);
                } else {
                    all_ok = false;
                    break;
                }
            }
            if all_ok && !combined.is_empty() {
                push_unique(combined);
            }
        }

        // Append single-char candidates for the first syllable as fallback
        for syl in &syllable_sets[0] {
            if let Some(cands) = lookup(syl) {
                for ch in cands.chars() {
                    push_unique(ch.to_string());
                }
            }
        }
    }

    out
}

/// Built-in high-frequency Chinese phrase/bigram lexicon for predictive association.
///
/// Entries are ordered by frequency; when the committed text ends with a prefix of
/// an entry, the remaining suffix is offered as an association candidate.
const ASSOCIATION_WORDS: &[&str] = &[
    // Common literary / reading / general phrases
    "中国",
    "中文",
    "中心",
    "中学",
    "中间",
    "中华",
    "中世纪",
    "双拼",
    "双向",
    "双眼",
    "双手",
    "双方",
    "双重",
    "红楼梦",
    "红楼",
    "红色",
    "红军",
    "红日",
    "红尘",
    "楼梦",
    "楼阁",
    "楼上",
    "楼下",
    "梦想",
    "梦境",
    "梦幻",
    "梦回",
    "输入法",
    "输入",
    "输出",
    "输赢",
    "联想",
    "联系",
    "联合",
    "联盟",
    "连续",
    "阅读器",
    "阅读",
    "阅历",
    "阅览",
    "墨水屏",
    "墨水",
    "墨迹",
    "墨阅",
    "世界",
    "世纪",
    "世间",
    "世人",
    "世代",
    "时间",
    "时代",
    "时候",
    "时刻",
    "历史",
    "历史学",
    "历代",
    "历程",
    "文学",
    "文化",
    "文明",
    "文章",
    "文字",
    "文件",
    "文艺",
    "学习",
    "学术",
    "学校",
    "学生",
    "学者",
    "学科",
    "生活",
    "生命",
    "生长",
    "生产",
    "生存",
    "生物",
    "人们",
    "人生",
    "人类",
    "人物",
    "人民",
    "人性",
    "人文",
    "我们",
    "我的",
    "我国",
    "我自己",
    "他们",
    "她们",
    "它们",
    "你好",
    "你们",
    "你的",
    "好的",
    "好看",
    "好吃",
    "好玩",
    "好像",
    "好评",
    "一个",
    "一起",
    "一直",
    "一切",
    "一定",
    "一般",
    "一样",
    "一生",
    "不是",
    "不能",
    "不要",
    "不知",
    "不过",
    "不断",
    "不同",
    "不错",
    "可以",
    "可能",
    "可是",
    "可见",
    "可爱",
    "没有",
    "没事",
    "没关系",
    "什么",
    "什么时候",
    "因为",
    "因此",
    "因而",
    "所以",
    "所有",
    "所在",
    "如果",
    "如何",
    "如今",
    "如此",
    "但是",
    "但也",
    "但愿",
    "已经",
    "已知",
    "现在",
    "现代",
    "现实",
    "现象",
    "现场",
    "开始",
    "开发",
    "开放",
    "开心",
    "开头",
    "工作",
    "工具",
    "工程",
    "工业",
    "问题",
    "问候",
    "问答",
    "系统",
    "系列",
    "功能",
    "功夫",
    "设置",
    "设计",
    "设备",
    "搜索",
    "搜寻",
    "书架",
    "书籍",
    "书签",
    "书单",
    "书评",
    "书店",
    "书本",
    "书名",
    "目录",
    "目标",
    "目前",
    "目光",
    "章节",
    "章回",
    "字体",
    "字号",
    "字典",
    "字符",
    "刷新",
    "刷屏",
    "同步",
    "同时",
    "同样",
    "同学",
    "同事",
    "网络",
    "网页",
    "网址",
    "网友",
    "笔记",
    "笔记本",
    "笔墨",
    "翻译",
    "翻页",
    "下载",
    "下午",
    "下面",
    "下一章",
    "下一页",
    "上一页",
    "上一章",
    "上午",
    "上面",
    "今天",
    "今年",
    "今后",
    "今日",
    "明天",
    "明年",
    "明白",
    "明显",
    "昨天",
    "昨晚",
    "喜欢",
    "喜爱",
    "喜剧",
    "知识",
    "知道",
    "知己",
    "思想",
    "思考",
    "思维",
    "思路",
    "故事",
    "故乡",
    "故宫",
    "小说",
    "小学",
    "小时",
    "小心",
    "科学",
    "科技",
    "科幻",
    "科普",
    "哲学",
    "哲理",
    "经济",
    "经济学",
    "经验",
    "经历",
    "经典",
    "社会",
    "社会主义",
    "社区",
    "政治",
    "政策",
    "政府",
    "心理",
    "心理学",
    "心情",
    "心灵",
    "心思",
    "自然",
    "自己",
    "自由",
    "自动",
    "自信",
    "非常",
    "非凡",
    "重要",
    "重新",
    "重点",
    "重视",
    "重复",
    "简单",
    "简介",
    "简体",
    "繁体",
    "繁荣",
    "快乐",
    "快速",
    "快慢",
    "安静",
    "安全",
    "安排",
    "安装",
    "经典",
    "精神",
    "精彩",
    "精准",
    "发现",
    "发展",
    "发生",
    "发明",
    "发布",
    "方法",
    "方式",
    "方向",
    "方便",
    "方案",
    "结果",
    "结束",
    "结构",
    "结合",
    "结局",
    "完全",
    "完成",
    "完美",
    "完整",
    "改变",
    "改善",
    "改进",
    "改革",
    "需要",
    "需求",
    "希望",
    "希冀",
    "感觉",
    "感受",
    "感动",
    "感谢",
    "感情",
    "理解",
    "理论",
    "理想",
    "理由",
    "内容",
    "内部",
    "内存",
    "地方",
    "地图",
    "地球",
    "地区",
    "地位",
    "国家",
    "国际",
    "国民",
    "国学",
    "城市",
    "成长",
    "成功",
    "成为",
    "成就",
    "成员",
    "语言",
    "语文",
    "语法",
    "语气",
    "音乐",
    "声音",
    "音响",
    "电影",
    "电视",
    "电脑",
    "电子书",
    "电子",
    "手机",
    "手写",
    "手册",
    "朋友",
    "朋友圈",
    "家庭",
    "家人",
    "家长",
    "家乡",
    "孩子",
    "孩童",
    "老师",
    "老年",
    "老人",
    "老板",
    "医生",
    "医院",
    "医学",
    "旅行",
    "旅游",
    "旅途",
    "风景",
    "风格",
    "风险",
    "风雨",
    "天气",
    "天下",
    "天空",
    "天才",
    "天堂",
    "春天",
    "春秋",
    "春节",
    "夏天",
    "夏日",
    "秋天",
    "秋风",
    "冬天",
    "冬日",
    "太阳",
    "太空",
    "太平",
    "月亮",
    "月光",
    "月份",
    "星星",
    "星空",
    "星期",
];

/// Returns high-frequency predictive association suffixes based on the tail of `committed`.
///
/// Matches up to the last 2 characters of `committed` (preferring longer prefix matches first),
/// deduplicated while preserving frequency order.
pub fn associations(committed: &str) -> Vec<String> {
    let chars: Vec<char> = committed.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Try 2-char suffix first (e.g. "红楼" -> "梦"), then 1-char suffix (e.g. "中" -> "国", "文", ...).
    let max_prefix = chars.len().min(2);
    for prefix_len in (1..=max_prefix).rev() {
        let prefix: String = chars[chars.len() - prefix_len..].iter().collect();
        for &word in ASSOCIATION_WORDS {
            if let Some(rest) = word.strip_prefix(&prefix) {
                if !rest.is_empty() && seen.insert(rest.to_string()) {
                    out.push(rest.to_string());
                }
            }
        }
    }

    out
}

/// Looks up the exact candidate characters for a pinyin syllable.
///
/// Characters in the returned string are ordered by usage frequency.
pub fn lookup(syllable: &str) -> Option<&'static str> {
    let syl = syllable.trim().to_ascii_lowercase();
    let idx = SYLLABLES
        .binary_search_by_key(&syl.as_str(), |(k, _)| *k)
        .ok()?;
    Some(SYLLABLES[idx].1)
}

/// Retrieves single-character candidates for a pinyin query string.
///
/// If `query` is an exact syllable (e.g. "hong"), returns its candidates.
/// If `query` is a prefix of one or more syllables (e.g. "ho"), collects
/// candidates from all matching syllables in frequency order, deduplicated.
/// Returns an empty vector for invalid or unrecognized pinyin strings.
pub fn candidates(query: &str) -> Vec<char> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }

    if let Some(cands) = lookup(&q) {
        return cands.chars().collect();
    }

    // Prefix match across all syllables.
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    // Use binary search to locate the range of syllables starting with `q`.
    let start_idx = match SYLLABLES.binary_search_by_key(&q.as_str(), |(k, _)| *k) {
        Ok(i) => i,
        Err(i) => i,
    };

    for &(syl, chars_str) in &SYLLABLES[start_idx..] {
        if !syl.starts_with(&q) {
            break;
        }
        for ch in chars_str.chars() {
            if seen.insert(ch) {
                out.push(ch);
            }
        }
    }

    out
}

/// Returns the primary pinyin syllable for a Chinese character.
///
/// For polyphonic characters, returns the most frequent/common reading.
pub fn char_primary_pinyin(c: char) -> Option<&'static str> {
    match CHAR_ENTRIES.binary_search_by_key(&c, |&(k, _, _)| k) {
        Ok(idx) => Some(SYLLABLES[CHAR_ENTRIES[idx].2 as usize].0),
        Err(_) => None,
    }
}

/// Returns the primary pinyin initial letter ('a'..='z') for a Chinese character.
pub fn char_pinyin_initial(c: char) -> Option<char> {
    char_primary_pinyin(c).and_then(|s| s.chars().next())
}

/// Returns the initial letter bitmask for a Chinese character.
///
/// Bit 0 corresponds to 'a', bit 25 corresponds to 'z'.
/// Returns 0 for non-Chinese or unmapped characters.
pub fn char_initial_mask(c: char) -> u32 {
    match CHAR_ENTRIES.binary_search_by_key(&c, |&(k, _, _)| k) {
        Ok(idx) => CHAR_ENTRIES[idx].1,
        Err(_) => 0,
    }
}

/// Checks whether character `c` has the given pinyin initial ('a'..='z').
pub fn char_has_initial(c: char, initial: char) -> bool {
    let initial = initial.to_ascii_lowercase();
    if !initial.is_ascii_lowercase() {
        return false;
    }
    let bit = 1 << ((initial as u8) - b'a');
    (char_initial_mask(c) & bit) != 0
}

/// Checks if a sequence of Chinese characters in `text` has pinyin initials
/// matching `query` (case-insensitive ASCII string).
///
/// For example, "hlm" matches "红楼梦", "cxq" matches "曹雪芹".
pub fn match_initials(text: &str, query: &str) -> bool {
    let q: Vec<char> = query
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    if q.is_empty() {
        return false;
    }

    let text_chars: Vec<char> = text.chars().collect();
    if text_chars.is_empty() {
        return false;
    }

    // Check at every possible start position in text.
    for start in 0..text_chars.len() {
        let mut text_idx = start;
        let mut q_idx = 0;

        while text_idx < text_chars.len() && q_idx < q.len() {
            let tc = text_chars[text_idx];
            let qc = q[q_idx];

            if char_has_initial(tc, qc) {
                q_idx += 1;
                text_idx += 1;
            } else if tc.is_ascii_alphabetic() && tc.to_ascii_lowercase() == qc {
                // If text contains latin character, match directly
                q_idx += 1;
                text_idx += 1;
            } else if char_initial_mask(tc) == 0
                && (tc.is_whitespace() || tc.is_ascii_punctuation())
            {
                // Skip punctuation/whitespace in text
                text_idx += 1;
            } else {
                break;
            }
        }

        if q_idx == q.len() {
            return true;
        }
    }

    false
}

/// Matches a sequence of syllables and initials against a query.
/// Supports:
/// - Exact initials matching ("hlm" matches "红楼梦")
/// - Full pinyin prefix matching ("hong", "hongl", "honglou", "hongloumeng")
/// - Mixed syllables and initials ("honglm", "hongl")
pub fn match_pinyin_seq(syllables: &[&str], initials: &str, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return false;
    }
    let q_bytes = q.as_bytes();
    let n = syllables.len();
    if n == 0 {
        return false;
    }
    let init_bytes = initials.as_bytes();

    for start in 0..n {
        if match_pinyin_seq_helper(syllables, init_bytes, start, q_bytes, 0) {
            return true;
        }
    }
    false
}

fn match_pinyin_seq_helper(
    syllables: &[&str],
    init_bytes: &[u8],
    c_idx: usize,
    q_bytes: &[u8],
    q_idx: usize,
) -> bool {
    if q_idx == q_bytes.len() {
        return true;
    }
    if c_idx >= syllables.len() {
        return false;
    }

    // Option 1: match initial letter
    if c_idx < init_bytes.len()
        && q_bytes[q_idx] == init_bytes[c_idx]
        && match_pinyin_seq_helper(syllables, init_bytes, c_idx + 1, q_bytes, q_idx + 1)
    {
        return true;
    }

    // Option 2: match full syllable or syllable prefix
    let syl = syllables[c_idx].as_bytes();
    let rem_q = &q_bytes[q_idx..];
    if syl.starts_with(rem_q) {
        return true;
    }
    if rem_q.starts_with(syl)
        && match_pinyin_seq_helper(syllables, init_bytes, c_idx + 1, q_bytes, q_idx + syl.len())
    {
        return true;
    }

    false
}

/// Matches a book's title and author against a user query string.
///
/// Normalizes both book metadata and user query to Simplified Chinese before matching.
/// Matches if:
/// 1. Query is a substring of simplified title or author.
/// 2. Query matches pinyin initials or full pinyin prefix sequence (e.g. "hong", "hlm", "honglou").
pub fn matches_book(title: &str, author: &str, query: &str) -> bool {
    let q_norm = to_simplified_str(query);
    let q = q_norm.trim();
    if q.is_empty() {
        return false;
    }

    let t_simp = to_simplified_str(title);
    let a_simp = to_simplified_str(author);

    // 1. Direct substring match on simplified text
    if t_simp.contains(q) || a_simp.contains(q) {
        return true;
    }

    // 2. Extract syllables and initials
    let mut t_syls = Vec::new();
    let mut t_inits = String::new();
    for c in t_simp.chars() {
        if let Some(syl) = char_primary_pinyin(c) {
            t_syls.push(syl);
            t_inits.push(syl.chars().next().unwrap());
        } else if c.is_ascii_alphabetic() {
            t_inits.push(c.to_ascii_lowercase());
        }
    }

    let mut a_syls = Vec::new();
    let mut a_inits = String::new();
    for c in a_simp.chars() {
        if let Some(syl) = char_primary_pinyin(c) {
            a_syls.push(syl);
            a_inits.push(syl.chars().next().unwrap());
        } else if c.is_ascii_alphabetic() {
            a_inits.push(c.to_ascii_lowercase());
        }
    }

    // Initials substring match
    if t_inits.contains(q) || a_inits.contains(q) {
        return true;
    }

    // Syllables sequence / prefix match
    if match_pinyin_seq(&t_syls, &t_inits, q) || match_pinyin_seq(&a_syls, &a_inits, q) {
        return true;
    }

    // Fallback: multi-tone initials match
    if match_initials(&t_simp, q) || match_initials(&a_simp, q) {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_syllables_lookup() {
        let ba = lookup("ba").expect("ba should exist");
        assert!(ba.starts_with("吧把八爸"));

        let hong = lookup("hong").expect("hong should exist");
        assert!(hong.starts_with("红宏洪哄鸿"));

        let zhong = lookup("zhong").expect("zhong should exist");
        assert!(zhong.contains('中'));
        assert!(zhong.contains('重'));

        let ni = lookup("ni").expect("ni should exist");
        assert!(ni.starts_with("你拟尼呢泥"));

        let hao = lookup("hao").expect("hao should exist");
        assert!(hao.starts_with("好号浩豪"));
        assert!(hao.contains('毫'));
    }

    #[test]
    fn polyphonic_characters() {
        // 重: zhong / chong
        let zhong = lookup("zhong").expect("zhong");
        let chong = lookup("chong").expect("chong");
        assert!(zhong.contains('重'));
        assert!(chong.contains('重'));

        assert!(char_has_initial('重', 'z'));
        assert!(char_has_initial('重', 'c'));

        // 行: hang / xing
        let hang = lookup("hang").expect("hang");
        let xing = lookup("xing").expect("xing");
        assert!(hang.contains('行'));
        assert!(xing.contains('行'));

        assert!(char_has_initial('行', 'h'));
        assert!(char_has_initial('行', 'x'));

        // 乐: le / yue
        let le = lookup("le").expect("le");
        let yue = lookup("yue").expect("yue");
        assert!(le.contains('乐'));
        assert!(yue.contains('乐'));

        assert!(char_has_initial('乐', 'l'));
        assert!(char_has_initial('乐', 'y'));
    }

    #[test]
    fn invalid_and_empty_syllables() {
        assert_eq!(lookup(""), None);
        assert_eq!(lookup("   "), None);
        assert_eq!(lookup("xyz"), None);
        assert_eq!(lookup("123"), None);
        assert_eq!(lookup("!@#"), None);

        assert!(candidates("").is_empty());
        assert!(candidates("xyz").is_empty());
        assert!(candidates("123").is_empty());
    }

    #[test]
    fn prefix_candidates() {
        let cands_ho = candidates("ho");
        assert!(!cands_ho.is_empty());
        assert!(cands_ho.contains(&'红'));

        let cands_h = candidates("h");
        assert!(!cands_h.is_empty());
        assert!(cands_h.contains(&'哈'));
        assert!(cands_h.contains(&'红'));
    }

    #[test]
    fn pinyin_initials_matching() {
        assert!(match_initials("红楼梦", "hlm"));
        assert!(match_initials("红楼梦", "hl"));
        assert!(match_initials("红楼梦", "lm"));
        assert!(!match_initials("红楼梦", "abc"));

        assert!(match_initials("曹雪芹", "cxq"));
        assert!(match_initials("曹雪芹", "cx"));
        assert!(!match_initials("曹雪芹", "z"));

        // Polyphone matching
        assert!(match_initials("重复", "cf"));
        assert!(match_initials("重复", "zf"));

        // Mixed with whitespace / punctuation
        assert!(match_initials("平凡 的 世界", "pfdsj"));
    }

    #[test]
    fn book_matching() {
        let title = "紅樓夢";
        let author = "曹雪芹";

        // Traditional title with simplified candidate query
        assert!(matches_book(title, author, "红"));
        assert!(matches_book(title, author, "楼"));
        assert!(matches_book(title, author, "梦"));

        // Traditional title with traditional query
        assert!(matches_book(title, author, "紅"));
        assert!(matches_book(title, author, "樓"));

        // Author substring
        assert!(matches_book(title, author, "曹"));
        assert!(matches_book(title, author, "雪芹"));

        // Uncommitted pinyin & prefix matching
        assert!(matches_book(title, author, "hong"));
        assert!(matches_book(title, author, "hlm"));
        assert!(matches_book(title, author, "honglou"));
        assert!(matches_book(title, author, "hongl"));
        assert!(matches_book(title, author, "hongloum"));
        assert!(matches_book(title, author, "cxq"));
        assert!(matches_book(title, author, "cao"));
        assert!(matches_book(title, author, "caoxue"));

        // Non-match
        assert!(!matches_book(title, author, "三国"));
        assert!(!matches_book(title, author, "luoxun"));

        // Latin book
        assert!(matches_book("War and Peace", "Leo Tolstoy", "peace"));
        assert!(matches_book("War and Peace", "Leo Tolstoy", "tolstoy"));
    }
}
