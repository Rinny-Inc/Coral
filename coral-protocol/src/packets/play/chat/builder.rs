use std::borrow::Cow;

use crate::packets::play::chat::{ChatMessageOut, builder::HoverEvent::ShowText};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub enum ChatColor {
    Black,
    DarkBlue,
    DarkGreen,
    DarkAqua,
    DarkRed,
    DarkPurple,
    Gold,
    Gray,
    DarkGray,
    Blue,
    Green,
    Aqua,
    Red,
    LightPurple,
    Yellow,
    White,
    Reset,
}
impl ChatColor {
    pub const COLOR_CHAR: char = '\u{a7}';
    const FORMAT_CODE: u128 = Self::format_code_mask();
    const DIRECT_SCAN_LIMIT: usize = 64;

    pub fn code(&self) -> char {
        match self {
            ChatColor::Black => '0',
            ChatColor::DarkBlue => '1',
            ChatColor::DarkGreen => '2',
            ChatColor::DarkAqua => '3',
            ChatColor::DarkRed => '4',
            ChatColor::DarkPurple => '5',
            ChatColor::Gold => '6',
            ChatColor::Gray => '7',
            ChatColor::DarkGray => '8',
            ChatColor::Blue => '9',
            ChatColor::Green => 'a',
            ChatColor::Aqua => 'b',
            ChatColor::Red => 'c',
            ChatColor::LightPurple => 'd',
            ChatColor::Yellow => 'e',
            ChatColor::White => 'f',
            ChatColor::Reset => 'r',
        }
    }
    pub fn from_code(code: char) -> Option<Self> {
        Some(match code.to_ascii_lowercase() {
            '0' => ChatColor::Black,
            '1' => ChatColor::DarkBlue,
            '2' => ChatColor::DarkGreen,
            '3' => ChatColor::DarkAqua,
            '4' => ChatColor::DarkRed,
            '5' => ChatColor::DarkPurple,
            '6' => ChatColor::Gold,
            '7' => ChatColor::Gray,
            '8' => ChatColor::DarkGray,
            '9' => ChatColor::Blue,
            'a' => ChatColor::Green,
            'b' => ChatColor::Aqua,
            'c' => ChatColor::Red,
            'd' => ChatColor::LightPurple,
            'e' => ChatColor::Yellow,
            'f' => ChatColor::White,
            'r' => ChatColor::Reset,
            _ => return None,
        })
    }

    pub fn name(&self) -> &str {
        match self {
            ChatColor::Black => "black",
            ChatColor::DarkBlue => "dark_blue",
            ChatColor::DarkGreen => "dark_green",
            ChatColor::DarkAqua => "dark_aqua",
            ChatColor::DarkRed => "dark_red",
            ChatColor::DarkPurple => "dark_purple",
            ChatColor::Gold => "gold",
            ChatColor::Gray => "gray",
            ChatColor::DarkGray => "dark_gray",
            ChatColor::Blue => "blue",
            ChatColor::Green => "green",
            ChatColor::Aqua => "aqua",
            ChatColor::Red => "red",
            ChatColor::LightPurple => "light_purple",
            ChatColor::Yellow => "yellow",
            ChatColor::White => "white",
            ChatColor::Reset => "reset",
        }
    }

    const fn format_code_mask() -> u128 {
        let codes = b"0123456789abcdefklmnor";
        let mut mask: u128 = 0;
        let mut i = 0;
        while i < codes.len() {
            let lower = codes[i];
            mask |= 1 << lower;
            if lower >= b'a' && lower <= b'z' {
                mask |= 1 << (lower - 32);
            }
            i += 1;
        }
        mask
    }

    #[inline]
    fn is_code_byte(byte: u8) -> bool {
        byte < 128 && (Self::FORMAT_CODE >> byte) & 1 == 1
    }

    #[inline]
    pub fn is_format_code(code: char) -> bool {
        code.is_ascii() && Self::is_code_byte(code as u8)
    }

    fn next_code_at(text: &str, marker: char, from: usize) -> Option<usize> {
        debug_assert!(
            marker.is_ascii(),
            "byte comparison below truncates a wide marker; \
            translate_wide_marker handles those"
        );
        let bytes = text.as_bytes();

        if from + 1 < bytes.len()
            && bytes[from] == marker as u8
            && Self::is_code_byte(bytes[from + 1])
        {
            return Some(from);
        }

        let mut cursor = from;
        loop {
            let rest = &bytes[cursor..];
            let found = if rest.len() < Self::DIRECT_SCAN_LIMIT {
                rest.iter().position(|byte| *byte == marker as u8)
            } else {
                text[cursor..].find(marker)
            };
            let at = cursor + found?;
            if at + 1 < bytes.len() && Self::is_code_byte(bytes[at + 1]) {
                return Some(at);
            }
            cursor = at + marker.len_utf8();
            if cursor >= bytes.len() {
                return None;
            }
        }
    }

    pub fn translate_alternate_color_codes(alt_color_char: char, text: &str) -> Cow<'_, str> {
        if !alt_color_char.is_ascii() {
            return Self::translate_wide_marker(alt_color_char, text);
        }

        let Some(first) = Self::next_code_at(text, alt_color_char, 0) else {
            return Cow::Borrowed(text);
        };

        let mut out = String::with_capacity(text.len() + 8);
        Self::write_translation(alt_color_char, text, first, &mut out);
        Cow::Owned(out)
    }

    pub fn translate_into(alt_color_char: char, text: &str, out: &mut String) -> bool {
        if !alt_color_char.is_ascii() {
            match Self::translate_wide_marker(alt_color_char, text) {
                Cow::Borrowed(same) => {
                    out.push_str(same);
                    return false;
                }
                Cow::Owned(owned) => {
                    out.push_str(&owned);
                    return true;
                }
            }
        }

        let Some(first) = Self::next_code_at(text, alt_color_char, 0) else {
            out.push_str(text);
            return false;
        };

        out.reserve(text.len() + 8);
        Self::write_translation(alt_color_char, text, first, out);
        true
    }

    fn write_translation(alt_color_char: char, text: &str, first: usize, out: &mut String) {
        let bytes = text.as_bytes();
        let mut copied = 0;
        let mut at = first;

        loop {
            out.push_str(&text[copied..at]);
            out.push(Self::COLOR_CHAR);
            out.push(bytes[at + 1].to_ascii_lowercase() as char);
            copied = at + 2;

            match Self::next_code_at(text, alt_color_char, copied) {
                Some(next) => at = next,
                None => break,
            }
        }

        out.push_str(&text[copied..]);
    }

    fn translate_wide_marker(alt_color_char: char, text: &str) -> Cow<'_, str> {
        if !text.contains(alt_color_char) {
            return Cow::Borrowed(text);
        }
        let mut out = String::with_capacity(text.len() + 8);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == alt_color_char && chars.peek().copied().is_some_and(Self::is_format_code) {
                let code = chars.next().expect("peeked");
                out.push(Self::COLOR_CHAR);
                out.push(code.to_ascii_lowercase());
            } else {
                out.push(c);
            }
        }
        Cow::Owned(out)
    }
}

#[derive(Debug, Clone)]
pub enum ClickEvent {
    OpenUrl(String),
    RunCommand(String),
    SuggestCommand(String),
    ChangePage(i32),
    OpenFile(String),
}
impl ClickEvent {
    fn action(&self) -> &str {
        match self {
            ClickEvent::OpenUrl(_) => "open_url",
            ClickEvent::RunCommand(_) => "run_command",
            ClickEvent::SuggestCommand(_) => "suggest_command",
            ClickEvent::ChangePage(_) => "change_page",
            ClickEvent::OpenFile(_) => "open_file",
        }
    }
    fn value(&self) -> String {
        match self {
            ClickEvent::OpenUrl(v)
            | ClickEvent::RunCommand(v)
            | ClickEvent::SuggestCommand(v)
            | ClickEvent::OpenFile(v) => v.clone(),
            ClickEvent::ChangePage(p) => p.to_string(),
        }
    }

    fn to_json(&self) -> Value {
        json!({ "action": self.action(), "value": &self.value() })
    }
}

#[derive(Debug, Clone)]
pub enum HoverEvent {
    ShowText(String),
    ShowItem {
        id: String,
        count: i32,
        /// raw SNBT tag content, e.g. `{display:{Name:"Foo"}}` — passed through as-is
        tag: Option<String>,
    },
    ShowAchievement(String),
    ShowEntity {
        name: String,
        entity_type: Option<String>,
        id: String, // entity uuid
    },
}
impl HoverEvent {
    fn action(&self) -> &str {
        match self {
            HoverEvent::ShowText(_) => "show_text",
            HoverEvent::ShowItem { .. } => "show_item",
            HoverEvent::ShowAchievement(_) => "show_achievement",
            HoverEvent::ShowEntity { .. } => "show_entity",
        }
    }
    fn value(&self) -> String {
        match self {
            HoverEvent::ShowText(t) => t.clone(),
            HoverEvent::ShowItem { id, count, tag } => match tag {
                Some(t) => format!("{{id:\"{}\",Count:{},tag:{}}}", id, count, t),
                None => format!("{{id:\"{}\",Count:{}}}", id, count),
            },
            HoverEvent::ShowAchievement(a) => a.clone(),
            HoverEvent::ShowEntity {
                name,
                entity_type,
                id,
            } => match entity_type {
                Some(t) => format!("{{name:\"{}\",type:\"{}\",id:\"{}\"}}", name, t, id),
                None => format!("{{name:\"{}\",id:\"{}\"}}", name, id),
            },
        }
    }
    fn to_json(&self) -> Value {
        json!({ "action": self.action(), "value": &self.value() })
    }
}

#[derive(Debug, Clone)]
pub struct ChatBuilder {
    text: String,
    color: Option<ChatColor>,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    click_event: Option<ClickEvent>,
    hover_event: Option<HoverEvent>,
}
impl ChatBuilder {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            click_event: None,
            hover_event: None,
        }
    }

    pub fn color(mut self, color: ChatColor) -> Self {
        self.color = Some(color);
        self
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }

    pub fn click_event(mut self, event: ClickEvent) -> Self {
        self.click_event = Some(event);
        self
    }
    pub fn hover_event(mut self, event: HoverEvent) -> Self {
        self.hover_event = Some(event);
        self
    }
    pub fn click_url(self, url: impl Into<String>) -> Self {
        self.click_event(ClickEvent::OpenUrl(url.into()))
    }
    pub fn click_command(self, cmd: impl Into<String>) -> Self {
        self.click_event(ClickEvent::RunCommand(cmd.into()))
    }
    pub fn click_suggest(self, cmd: impl Into<String>) -> Self {
        self.click_event(ClickEvent::SuggestCommand(cmd.into()))
    }
    pub fn hover_text(self, text: impl Into<String>) -> Self {
        self.hover_event(ShowText(text.into()))
    }
    pub fn hover_item(self, id: impl Into<String>, count: i32) -> Self {
        self.hover_event(HoverEvent::ShowItem {
            id: id.into(),
            count,
            tag: None,
        })
    }

    fn build_value(&self) -> Value {
        let mut obj = json!({ "text": self.text });
        let map = obj.as_object_mut().unwrap();
        if let Some(color) = &self.color {
            map.insert("color".into(), json!(color.name()));
        }
        if self.bold {
            map.insert("bold".into(), json!(true));
        }
        if self.italic {
            map.insert("italic".into(), json!(true));
        }
        if self.underline {
            map.insert("underlined".into(), json!(true));
        }
        if self.strikethrough {
            map.insert("strikethrough".into(), json!(true));
        }
        if let Some(click) = &self.click_event {
            map.insert("clickEvent".into(), click.to_json());
        }
        if let Some(hover) = &self.hover_event {
            map.insert("hoverEvent".into(), hover.to_json());
        }
        obj
    }

    pub fn to_json(&self) -> String {
        self.build_value().to_string()
    }

    pub fn build(self) -> String {
        self.to_json()
    }

    pub fn into_packet(self) -> ChatMessageOut {
        ChatMessageOut::from_json(&self.build())
    }

    pub fn plain_json(text: &str) -> String {
        Self::new(text).build()
    }
    pub fn plain_text(json: &str) -> String {
        // "Recursion is bad" I know, idgasf imma come back to this later
        fn walk(value: &serde_json::Value, out: &mut String) {
            match value {
                serde_json::Value::String(s) => out.push_str(s),
                serde_json::Value::Array(items) => {
                    for item in items {
                        walk(item, out);
                    }
                }
                serde_json::Value::Object(map) => {
                    if let Some(serde_json::Value::String(text)) = map.get("text") {
                        out.push_str(text);
                    }
                    if let Some(extra) = map.get("extra") {
                        walk(extra, out);
                    }
                }
                _ => {}
            }
        }
        match serde_json::from_str::<serde_json::Value>(json) {
            Ok(value) => {
                let mut out = String::new();
                walk(&value, &mut out);
                out
            }
            Err(_) => json.to_string(),
        }
    }
    pub fn colored_json(text: &str, color: ChatColor) -> String {
        Self::new(text).color(color).build()
    }

    pub fn chat_message(format: &str, username: &str, message: &str) -> String {
        let formatted = format
            .replace("{username}", username)
            .replace("{message}", message);
        tracing::info!("[CHAT] {}", formatted);
        Self::new(formatted).build()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ChatAppender {
    segments: Vec<ChatBuilder>,
}
impl ChatAppender {
    pub fn new() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    pub fn push(mut self, segment: ChatBuilder) -> Self {
        self.segments.push(segment);
        self
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.push(ChatBuilder::new(text))
    }

    pub fn build_value(self) -> Value {
        if self.segments.is_empty() {
            return json!({ "text": "" });
        }
        let mut iter = self.segments.iter();
        let mut root = iter.next().unwrap().build_value();
        let rest: Vec<Value> = iter.map(|s| s.build_value()).collect();
        if !rest.is_empty() {
            root.as_object_mut()
                .unwrap()
                .insert("extra".into(), Value::Array(rest));
        }
        root
    }

    pub fn build(self) -> String {
        self.build_value().to_string()
    }

    pub fn into_packet(self) -> ChatMessageOut {
        ChatMessageOut::from_json(&self.build())
    }
}

#[cfg(test)]
mod chat_color_tests {
    use super::*;

    const SECTION: char = ChatColor::COLOR_CHAR;

    fn tr(text: &str) -> Cow<'_, str> {
        ChatColor::translate_alternate_color_codes('&', text)
    }

    #[test]
    fn the_color_char_is_the_section_sign() {
        assert_eq!(SECTION, '§');
        assert_eq!(SECTION as u32, 0xA7);
    }

    #[test]
    fn a_colour_code_is_rewritten() {
        assert_eq!(tr("&cDenied"), "§cDenied");
    }

    #[test]
    fn every_code_the_client_knows_is_rewritten() {
        for code in "0123456789abcdefklmnor".chars() {
            let input = format!("&{code}x");
            assert_eq!(tr(&input), format!("{SECTION}{code}x"), "code {code}");
        }
    }

    #[test]
    fn codes_are_lowercased() {
        assert_eq!(tr("&CDenied"), "§cDenied");
        assert_eq!(tr("&L&OBold italic"), "§l§oBold italic");
    }

    #[test]
    fn a_marker_with_no_code_after_it_is_left_alone() {
        assert_eq!(tr("&z"), "&z");
        assert_eq!(tr("Tom & Jerry"), "Tom & Jerry");
        assert_eq!(tr("100 & 7 = 4"), "100 & 7 = 4");
        assert_eq!(tr("&&"), "&&");
    }

    #[test]
    fn a_trailing_marker_is_left_alone() {
        assert_eq!(tr("price&"), "price&");
        assert_eq!(tr("&"), "&");
    }

    #[test]
    fn doubling_the_marker_does_not_escape_it() {
        assert_eq!(tr("&&c"), "&§c");
        assert_eq!(tr("&&&c"), "&&§c");
    }

    #[test]
    fn several_codes_in_one_string() {
        assert_eq!(tr("&6&lCoral&r &7the server"), "§6§lCoral§r §7the server");
    }

    #[test]
    fn an_empty_string_is_returned_unchanged() {
        assert_eq!(tr(""), "");
        assert_eq!(tr("x"), "x");
    }

    #[test]
    fn section_signs_already_in_the_text_are_untouched() {
        assert_eq!(tr("§cDenied"), "§cDenied");
        assert_eq!(tr("§c&aBoth"), "§c§aBoth");
    }

    #[test]
    fn a_different_marker_can_be_used() {
        assert_eq!(
            ChatColor::translate_alternate_color_codes('!', "!cDenied &cnot this"),
            "§cDenied &cnot this"
        );
    }

    #[test]
    fn multibyte_text_is_not_split() {
        assert_eq!(tr("&aCafé"), "§aCafé");
        assert_eq!(tr("héllo &bworld 🌊"), "héllo §bworld 🌊");
        assert_eq!(tr("🌊&c🌊"), "🌊§c🌊");
    }

    #[test]
    fn a_marker_that_is_itself_a_code_still_works() {
        assert_eq!(ChatColor::translate_alternate_color_codes('a', "aa"), "§a");
    }

    #[test]
    fn the_result_is_what_the_client_would_accept() {
        let translated = tr("&6&lCoral&z&&c& &r");
        let chars: Vec<char> = translated.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if *c == SECTION {
                let next = chars.get(i + 1);
                assert!(
                    next.is_some_and(|n| ChatColor::is_format_code(*n)),
                    "dangling section sign at {i} in {translated:?}"
                );
            }
        }
    }

    #[test]
    fn text_with_nothing_to_translate_is_not_copied() {
        for text in [
            "",
            "x",
            "hello world",
            "&",
            "&z",
            "Tom & Jerry",
            "100 & 7 = 4",
            "trailing &",
            "&&",
            "already §ccoloured",
            "héllo 🌊 world",
        ] {
            let got = tr(text);
            assert!(
                matches!(got, Cow::Borrowed(_)),
                "{text:?} was copied needlessly"
            );
            assert_eq!(got.as_ptr(), text.as_ptr(), "{text:?} is not the input");
        }
    }

    #[test]
    fn text_with_codes_is_owned() {
        for text in ["&cx", "a&cb", "&&c"] {
            assert!(matches!(tr(text), Cow::Owned(_)), "{text:?}");
        }
    }

    #[test]
    fn the_code_mask_agrees_with_a_plain_search() {
        const ALL: &str = "0123456789AaBbCcDdEeFfKkLlMmNnOoRr";
        for byte in 0u8..=127 {
            let c = byte as char;
            assert_eq!(
                ChatColor::is_format_code(c),
                ALL.contains(c),
                "disagreement on {c:?} ({byte})"
            );
        }
    }

    #[test]
    fn no_byte_of_a_multibyte_character_is_ever_a_code() {
        for c in ['é', '§', '🌊', 'Ω', '中'] {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).as_bytes() {
                assert!(*byte >= 0x80, "{c:?} has an ASCII byte {byte:#x}");
                assert!(!ChatColor::is_format_code(*byte as char));
            }
        }
    }

    #[test]
    fn a_long_run_of_codes_comes_out_whole() {
        let input: String = (0..64).map(|_| "&a&l").collect();
        let expected: String = (0..64).map(|_| "§a§l").collect();
        assert_eq!(tr(&input), expected);
    }

    #[test]
    fn a_code_run_inside_long_text_is_found() {
        let text = format!("{}&cmiddle{}", "x".repeat(500), "y".repeat(500));
        let expected = format!("{}§cmiddle{}", "x".repeat(500), "y".repeat(500));
        assert_eq!(tr(&text), expected);
    }

    #[test]
    fn a_wide_marker_still_works() {
        assert_eq!(
            ChatColor::translate_alternate_color_codes('¤', "¤cDenied &cnot this"),
            "§cDenied &cnot this"
        );
        let untouched = "nothing here";
        let got = ChatColor::translate_alternate_color_codes('¤', untouched);
        assert!(matches!(got, Cow::Borrowed(_)));
    }

    #[test]
    fn translating_into_a_buffer_matches_the_borrowing_form() {
        let mut buf = String::new();
        for text in [
            "",
            "x",
            "&",
            "&z",
            "&cx",
            "&&c",
            "&6&lCoral&r &7server",
            "héllo &bworld 🌊",
            "nothing to do here",
        ] {
            buf.clear();
            let rewrote = ChatColor::translate_into('&', text, &mut buf);
            assert_eq!(buf, tr(text), "{text:?}");
            assert_eq!(rewrote, matches!(tr(text), Cow::Owned(_)), "{text:?}");
        }
    }

    #[test]
    fn translating_into_a_buffer_appends_rather_than_replacing() {
        let mut buf = String::from("prefix ");
        ChatColor::translate_into('&', "&cred", &mut buf);
        assert_eq!(buf, "prefix §cred");
    }

    #[test]
    fn a_reused_buffer_stops_allocating() {
        let mut buf = String::with_capacity(256);
        let grown = buf.capacity();
        for _ in 0..1000 {
            buf.clear();
            ChatColor::translate_into('&', "&6&lCoral &8| &7server &bhere", &mut buf);
        }
        assert_eq!(buf.capacity(), grown, "the buffer was reallocated");
        assert_eq!(buf, "§6§lCoral §8| §7server §bhere");
    }

    #[test]
    fn a_wide_marker_works_through_the_buffer_form_too() {
        let mut buf = String::new();
        assert!(ChatColor::translate_into('¤', "¤cDenied", &mut buf));
        assert_eq!(buf, "§cDenied");

        buf.clear();
        assert!(!ChatColor::translate_into('¤', "nothing", &mut buf));
        assert_eq!(buf, "nothing");
    }

    #[test]
    fn codes_round_trip_through_the_colour_table() {
        for colour in [
            ChatColor::Black,
            ChatColor::DarkBlue,
            ChatColor::DarkGreen,
            ChatColor::DarkAqua,
            ChatColor::DarkRed,
            ChatColor::DarkPurple,
            ChatColor::Gold,
            ChatColor::Gray,
            ChatColor::DarkGray,
            ChatColor::Blue,
            ChatColor::Green,
            ChatColor::Aqua,
            ChatColor::Red,
            ChatColor::LightPurple,
            ChatColor::Yellow,
            ChatColor::White,
            ChatColor::Reset,
        ] {
            let code = colour.code();
            let back = ChatColor::from_code(code).expect("code is not a colour");
            assert_eq!(
                back.name(),
                colour.name(),
                "code {code} round-tripped wrong"
            );
            assert!(ChatColor::is_format_code(code));
            assert!(ChatColor::is_format_code(code.to_ascii_uppercase()));
        }
    }

    #[test]
    fn every_colour_has_its_own_code() {
        let codes = "0123456789abcdefr";
        let mapped: Vec<char> = codes
            .chars()
            .map(|c| ChatColor::from_code(c).expect("not a colour").code())
            .collect();
        assert_eq!(mapped.iter().collect::<String>(), codes);
    }

    #[test]
    fn the_formatting_codes_are_not_colours() {
        for code in "klmno".chars() {
            assert!(ChatColor::from_code(code).is_none(), "code {code}");
            assert!(ChatColor::is_format_code(code), "code {code}");
        }
    }

    #[test]
    fn nothing_else_is_a_code() {
        for code in "ghijpqstuvwxyz!@ §-_".chars() {
            assert!(
                !ChatColor::is_format_code(code),
                "char {code:?} is not a code"
            );
            assert!(ChatColor::from_code(code).is_none(), "char {code:?}");
        }
    }
}

#[cfg(test)]
mod plain_text_tests {
    use super::*;

    #[test]
    fn a_json_string_literal_loses_its_quotes() {
        assert_eq!(ChatBuilder::plain_text("\"hello\""), "hello");
    }

    #[test]
    fn an_untouched_line_comes_back_empty() {
        assert_eq!(ChatBuilder::plain_text("\"\""), "");
    }

    #[test]
    fn an_object_yields_its_text() {
        assert_eq!(ChatBuilder::plain_text(r#"{"text":"shop"}"#), "shop");
    }

    #[test]
    fn extra_children_are_joined_in_order() {
        assert_eq!(
            ChatBuilder::plain_text(r#"{"text":"a","extra":[{"text":"b"},{"text":"c"}]}"#),
            "abc"
        );
    }

    #[test]
    fn unparseable_input_is_kept_as_it_is() {
        assert_eq!(ChatBuilder::plain_text("bare text"), "bare text");
    }

    #[test]
    fn a_round_trip_through_plain_json_is_the_identity() {
        for line in ["", "shop", "a b c", "x\"y"] {
            assert_eq!(
                ChatBuilder::plain_text(&ChatBuilder::plain_json(line)),
                line
            );
        }
    }
}
