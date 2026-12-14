// SPDX-License-Identifier: AGPL-3.0-or-later
//! State management for the screen keyboard and input method.

use super::pinyin::{self, PinyinScheme};

/// Keyboard input mode: Chinese (pinyin) or English (direct text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum InputMode {
    #[default]
    Chinese,
    English,
}

/// The active keyboard page: standard QWERTY letters or numbers/symbols.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyboardPage {
    #[default]
    Letters,
    Symbols,
}

/// Shift state for English letters: off, next letter only, or caps lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shift {
    #[default]
    Off,
    Once,
    Lock,
}

/// The complete state of the on-screen keyboard, candidate bar, and input text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardState {
    pub mode: InputMode,
    /// Active Chinese pinyin scheme (Full / Xiaohe / Ziranma).
    pub scheme: PinyinScheme,
    pub page: KeyboardPage,
    /// Uncommitted pinyin syllable string (e.g. "hong" or Shuangpin "vs").
    pub pinyin: String,
    /// Text already committed to the input field.
    pub committed: String,
    /// Current 0-based candidate page index.
    pub cand_page: usize,
    /// Number of candidates displayed per page (default: 7).
    pub cands_per_page: usize,
    /// Cached phrase and single-character candidates for the current pinyin string.
    pub all_candidates: Vec<String>,
    /// Predictive association candidates shown after committing text.
    pub associations: Vec<String>,
    /// Uppercase state for English letter input.
    pub shift: Shift,
}

impl Default for KeyboardState {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardState {
    pub const DEFAULT_CANDS_PER_PAGE: usize = 7;

    /// Creates a fresh keyboard state in Chinese mode on the Letters page.
    pub fn new() -> Self {
        Self {
            mode: InputMode::Chinese,
            scheme: PinyinScheme::Full,
            page: KeyboardPage::Letters,
            pinyin: String::new(),
            committed: String::new(),
            cand_page: 0,
            cands_per_page: Self::DEFAULT_CANDS_PER_PAGE,
            all_candidates: Vec::new(),
            associations: Vec::new(),
            shift: Shift::Off,
        }
    }

    /// Creates a keyboard state preloaded with committed text.
    pub fn with_committed(committed: &str) -> Self {
        let mut s = Self::new();
        s.committed = committed.to_string();
        s
    }

    /// The effective query text: committed text if non-empty, otherwise pinyin or top candidate.
    pub fn query(&self) -> String {
        if !self.committed.is_empty() {
            self.committed.clone()
        } else if !self.all_candidates.is_empty() {
            self.all_candidates[0].clone()
        } else {
            self.pinyin.clone()
        }
    }

    /// Returns true when the candidate bar is displaying predictive associations
    /// (i.e. Chinese mode, no uncommitted pinyin, and non-empty associations).
    pub fn is_showing_associations(&self) -> bool {
        self.mode == InputMode::Chinese && self.pinyin.is_empty() && !self.associations.is_empty()
    }

    /// Total number of active candidate entries (pinyin candidates or associations).
    pub fn total_candidate_count(&self) -> usize {
        if !self.all_candidates.is_empty() {
            self.all_candidates.len()
        } else if self.is_showing_associations() {
            self.associations.len()
        } else {
            0
        }
    }

    /// Total number of candidate pages for the current pinyin or associations.
    pub fn total_cand_pages(&self) -> usize {
        let total = self.total_candidate_count();
        if total == 0 {
            0
        } else {
            total.div_ceil(self.cands_per_page)
        }
    }

    /// The slice of pinyin candidates visible on the current page.
    pub fn current_candidates(&self) -> &[String] {
        if self.all_candidates.is_empty() {
            &[]
        } else {
            let start = self.cand_page * self.cands_per_page;
            if start >= self.all_candidates.len() {
                &[]
            } else {
                let end = (start + self.cands_per_page).min(self.all_candidates.len());
                &self.all_candidates[start..end]
            }
        }
    }

    /// Labels visible on the current candidate page (pinyin chars or association words).
    pub fn current_candidate_labels(&self) -> Vec<String> {
        if !self.all_candidates.is_empty() {
            self.current_candidates().to_vec()
        } else if self.is_showing_associations() {
            let start = self.cand_page * self.cands_per_page;
            if start >= self.associations.len() {
                Vec::new()
            } else {
                let end = (start + self.cands_per_page).min(self.associations.len());
                self.associations[start..end].to_vec()
            }
        } else {
            Vec::new()
        }
    }

    fn refresh_associations(&mut self) {
        if self.mode == InputMode::Chinese && self.pinyin.is_empty() && !self.committed.is_empty() {
            self.associations = pinyin::associations(&self.committed);
        } else {
            self.associations.clear();
        }
    }

    pub fn has_prev_cand_page(&self) -> bool {
        self.cand_page > 0
    }

    pub fn has_next_cand_page(&self) -> bool {
        self.cand_page + 1 < self.total_cand_pages()
    }

    /// Handles a character key press.
    pub fn press_key(&mut self, ch: char) {
        if self.mode == InputMode::Chinese
            && self.page == KeyboardPage::Letters
            && ch.is_ascii_alphabetic()
        {
            self.associations.clear();
            self.pinyin.push(ch.to_ascii_lowercase());
            self.all_candidates = pinyin::candidates_for_scheme(&self.pinyin, self.scheme);
            self.cand_page = 0;
            return;
        }
        // Direct commitment (English mode or Symbol page or non-letter key).
        self.associations.clear();
        if ch.is_ascii_alphabetic() && self.shift != Shift::Off {
            self.committed.push(ch.to_ascii_uppercase());
            if self.shift == Shift::Once {
                self.shift = Shift::Off;
            }
            return;
        }
        self.committed.push(ch);
    }

    /// Handles space key press.
    ///
    /// In Chinese mode with candidates: commits the first candidate and loads associations.
    /// In Chinese mode with uncommitted pinyin but no candidates: commits pinyin directly.
    /// Otherwise: appends a space character.
    pub fn press_space(&mut self) {
        if self.mode == InputMode::Chinese && !self.all_candidates.is_empty() {
            self.committed.push_str(&self.all_candidates[0]);
            self.pinyin.clear();
            self.all_candidates.clear();
            self.cand_page = 0;
            self.refresh_associations();
        } else if !self.pinyin.is_empty() {
            self.committed.push_str(&self.pinyin);
            self.pinyin.clear();
            self.all_candidates.clear();
            self.associations.clear();
            self.cand_page = 0;
        } else {
            self.associations.clear();
            self.committed.push(' ');
        }
    }

    /// Handles delete / backspace key press.
    ///
    /// Deletes the last pinyin letter first; if pinyin is empty, deletes the last committed character.
    pub fn press_delete(&mut self) {
        if !self.pinyin.is_empty() {
            self.pinyin.pop();
            self.all_candidates = if self.pinyin.is_empty() {
                Vec::new()
            } else {
                pinyin::candidates_for_scheme(&self.pinyin, self.scheme)
            };
            self.cand_page = 0;
            if self.pinyin.is_empty() {
                self.refresh_associations();
            }
        } else if !self.committed.is_empty() {
            self.committed.pop();
            self.cand_page = 0;
            self.refresh_associations();
        }
    }

    /// Picks a candidate (pinyin character or predictive association) by 0-based index on the current page.
    pub fn pick_candidate(&mut self, index_on_page: usize) -> bool {
        let global_idx = self.cand_page * self.cands_per_page + index_on_page;
        if !self.all_candidates.is_empty() {
            if global_idx < self.all_candidates.len() {
                let chosen = self.all_candidates[global_idx].clone();
                self.committed.push_str(&chosen);
                self.pinyin.clear();
                self.all_candidates.clear();
                self.cand_page = 0;
                self.refresh_associations();
                return true;
            }
            return false;
        }
        if self.is_showing_associations() && global_idx < self.associations.len() {
            let chosen = self.associations[global_idx].clone();
            self.committed.push_str(&chosen);
            self.cand_page = 0;
            self.refresh_associations();
            return true;
        }
        false
    }

    pub fn prev_cand_page(&mut self) {
        if self.cand_page > 0 {
            self.cand_page -= 1;
        }
    }

    pub fn next_cand_page(&mut self) {
        if self.cand_page + 1 < self.total_cand_pages() {
            self.cand_page += 1;
        }
    }

    /// Switches between Chinese and English input modes.
    pub fn set_mode(&mut self, mode: InputMode) {
        if self.mode != mode {
            if !self.pinyin.is_empty() {
                self.committed.push_str(&self.pinyin);
                self.pinyin.clear();
                self.all_candidates.clear();
                self.cand_page = 0;
            }
            self.mode = mode;
            if mode == InputMode::English {
                self.associations.clear();
            } else {
                self.refresh_associations();
            }
        }
    }

    /// Sets the Chinese pinyin scheme (Full / Xiaohe / Ziranma) and ensures Chinese mode.
    pub fn set_scheme(&mut self, scheme: PinyinScheme) {
        self.mode = InputMode::Chinese;
        if self.scheme != scheme {
            self.scheme = scheme;
            self.cand_page = 0;
            if !self.pinyin.is_empty() {
                self.all_candidates = pinyin::candidates_for_scheme(&self.pinyin, self.scheme);
            }
        }
    }

    /// Cycles the Chinese pinyin scheme: Full -> Xiaohe -> Ziranma -> Full.
    pub fn cycle_scheme(&mut self) {
        let next = self.scheme.next();
        self.set_scheme(next);
    }

    /// Cycles the shift key: off → next letter uppercase → caps lock → off.
    pub fn press_shift(&mut self) {
        self.shift = match self.shift {
            Shift::Off => Shift::Once,
            Shift::Once => Shift::Lock,
            Shift::Lock => Shift::Off,
        };
    }

    /// Sets the active page (Letters or Symbols).
    pub fn set_page(&mut self, page: KeyboardPage) {
        self.page = page;
    }

    /// Toggles between Letters and Symbols page.
    pub fn toggle_page(&mut self) {
        self.page = match self.page {
            KeyboardPage::Letters => KeyboardPage::Symbols,
            KeyboardPage::Symbols => KeyboardPage::Letters,
        };
    }

    /// Resets all input and pages to the initial state.
    pub fn clear(&mut self) {
        self.pinyin.clear();
        self.committed.clear();
        self.cand_page = 0;
        self.all_candidates.clear();
        self.associations.clear();
        self.page = KeyboardPage::Letters;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_typing_and_candidate_selection() {
        let mut state = KeyboardState::new();
        assert_eq!(state.mode, InputMode::Chinese);
        assert_eq!(state.page, KeyboardPage::Letters);

        // Type "hong"
        for c in "hong".chars() {
            state.press_key(c);
        }
        assert_eq!(state.pinyin, "hong");
        assert!(!state.all_candidates.is_empty());
        assert_eq!(state.all_candidates[0], "红");

        // Pick 1st candidate "红"
        assert!(state.pick_candidate(0));
        assert_eq!(state.committed, "红");
        assert_eq!(state.pinyin, "");
        assert!(state.all_candidates.is_empty());

        // Type "lou"
        for c in "lou".chars() {
            state.press_key(c);
        }
        assert_eq!(state.pinyin, "lou");
        assert_eq!(state.all_candidates[0], "楼");

        // Space selects 1st candidate
        state.press_space();
        assert_eq!(state.committed, "红楼");
        assert_eq!(state.pinyin, "");

        // Type "meng"
        for c in "meng".chars() {
            state.press_key(c);
        }
        assert_eq!(state.pinyin, "meng");
        state.press_space();
        assert_eq!(state.committed, "红楼梦");
    }

    #[test]
    fn delete_behavior() {
        let mut state = KeyboardState::new();
        for c in "ho".chars() {
            state.press_key(c);
        }
        assert_eq!(state.pinyin, "ho");

        // Delete pops from pinyin
        state.press_delete();
        assert_eq!(state.pinyin, "h");

        state.press_delete();
        assert_eq!(state.pinyin, "");

        // Delete pops from committed
        state.committed = "红楼".to_string();
        state.press_delete();
        assert_eq!(state.committed, "红");
    }

    #[test]
    fn english_mode_direct_commit() {
        let mut state = KeyboardState::new();
        state.set_mode(InputMode::English);

        for c in "Rust".chars() {
            state.press_key(c);
        }
        assert_eq!(state.committed, "Rust");
        assert_eq!(state.pinyin, "");

        state.press_space();
        assert_eq!(state.committed, "Rust ");
    }

    #[test]
    fn symbols_mode() {
        let mut state = KeyboardState::new();
        state.toggle_page();
        assert_eq!(state.page, KeyboardPage::Symbols);

        state.press_key('1');
        state.press_key('2');
        state.press_key('3');
        assert_eq!(state.committed, "123");

        state.toggle_page();
        assert_eq!(state.page, KeyboardPage::Letters);
    }

    #[test]
    fn shift_once_then_lock() {
        let mut state = KeyboardState::new();
        state.set_mode(InputMode::English);
        state.press_shift();
        state.press_key('a');
        state.press_key('b');
        state.press_shift();
        state.press_shift();
        state.press_key('c');
        state.press_key('d');
        state.press_key('1');
        state.press_shift();
        state.press_key('e');
        assert_eq!(state.committed, "AbCD1e");
    }

    #[test]
    fn candidate_pagination() {
        let mut state = KeyboardState::new();
        for c in "hong".chars() {
            state.press_key(c);
        }
        assert!(state.total_cand_pages() > 1);
        assert!(!state.has_prev_cand_page());
        assert!(state.has_next_cand_page());

        let page0 = state.current_candidates().to_vec();
        assert_eq!(page0.len(), 7);

        state.next_cand_page();
        assert_eq!(state.cand_page, 1);
        assert!(state.has_prev_cand_page());
        let page1 = state.current_candidates().to_vec();
        assert_ne!(page0, page1);

        state.prev_cand_page();
        assert_eq!(state.cand_page, 0);
        assert_eq!(state.current_candidates(), &page0[..]);
    }

    #[test]
    fn xiaohe_and_ziranma_shuangpin_expansion() {
        let mut state = KeyboardState::new();
        state.set_scheme(PinyinScheme::Xiaohe);

        // Xiaohe: u + l -> shuang
        state.press_key('u');
        state.press_key('l');
        assert!(
            state.all_candidates.iter().any(|c| c == "双"),
            "Xiaohe 'ul' should produce '双', got {:?}",
            &state.all_candidates[..state.all_candidates.len().min(10)]
        );
        state.clear();

        // Xiaohe: v + s -> zhong
        state.set_scheme(PinyinScheme::Xiaohe);
        state.press_key('v');
        state.press_key('s');
        assert!(
            state.all_candidates.iter().any(|c| c == "中"),
            "Xiaohe 'vs' should produce '中'"
        );
        state.clear();

        // Ziranma: u + d -> shuang
        state.set_scheme(PinyinScheme::Ziranma);
        state.press_key('u');
        state.press_key('d');
        assert!(
            state.all_candidates.iter().any(|c| c == "双"),
            "Ziranma 'ud' should produce '双'"
        );
        state.clear();

        // Ziranma: l + b -> lou
        state.set_scheme(PinyinScheme::Ziranma);
        state.press_key('l');
        state.press_key('b');
        assert!(
            state.all_candidates.iter().any(|c| c == "楼"),
            "Ziranma 'lb' should produce '楼'"
        );
    }

    #[test]
    fn predictive_association_and_return_to_pinyin() {
        let mut state = KeyboardState::new();
        state.set_scheme(PinyinScheme::Xiaohe);

        // Type 'v' 's' -> 'zhong' -> pick '中'
        state.press_key('v');
        state.press_key('s');
        let zhong_idx = state
            .all_candidates
            .iter()
            .position(|c| c == "中")
            .expect("'中' should be in candidates");
        state.cand_page = zhong_idx / state.cands_per_page;
        assert!(state.pick_candidate(zhong_idx % state.cands_per_page));
        assert_eq!(state.committed, "中");

        // Associations should automatically appear (e.g. "国", "文", ...)
        assert!(state.is_showing_associations());
        assert!(
            state.associations.iter().any(|s| s == "国"),
            "Expected '国' in associations after '中', got {:?}",
            state.associations
        );

        // Pick association "国"
        let guo_idx = state
            .associations
            .iter()
            .position(|s| s == "国")
            .expect("'国' association");
        state.cand_page = guo_idx / state.cands_per_page;
        assert!(state.pick_candidate(guo_idx % state.cands_per_page));
        assert_eq!(state.committed, "中国");

        // Typing a new letter switches back to pinyin candidates
        state.press_key('h');
        assert!(!state.is_showing_associations());
        assert!(!state.all_candidates.is_empty());
    }
}
