// Codex/Grok config.toml용 마커로 감싼 TOML MCP 테이블 본문 관리
pub struct McpTomlConfig;

impl McpTomlConfig {
    pub const BEGIN: &'static str = "# BEGIN vox-mcp";
    pub const END: &'static str = "# END vox-mcp";

    pub fn upsert(existing: &str, fragment: &str) -> String {
        let block = format!(
            "{}\n{}\n{}\n",
            Self::BEGIN,
            fragment.trim_matches('\n'),
            Self::END
        );
        if let Some((start, end)) = Self::owned_block_range(existing) {
            let mut result = existing[..start].to_string();
            result.push_str(&block);
            result.push_str(&existing[end..]);
            return result;
        }
        let base = existing.trim();
        if base.is_empty() {
            block
        } else {
            format!("{base}\n\n{block}")
        }
    }

    pub fn remove_owned(existing: &str) -> String {
        if let Some((start, end)) = Self::owned_block_range(existing) {
            let mut result = existing[..start].to_string();
            result.push_str(&existing[end..]);
            result
        } else {
            existing.to_string()
        }
    }

    /// `command =` 키를 빼면 두 `[mcp_servers.vox]` 조각이 의미상 같은가.
    /// 설치 경로만 달라진 경우를 사용자 수정과 구분한다.
    pub fn same_except_command(a: &str, b: &str) -> bool {
        let Ok(doc_a) = a.parse::<toml_edit::DocumentMut>() else {
            return false;
        };
        let Ok(doc_b) = b.parse::<toml_edit::DocumentMut>() else {
            return false;
        };
        let Some(table_a) = Self::exclusive_vox_table(&doc_a) else {
            return false;
        };
        let Some(table_b) = Self::exclusive_vox_table(&doc_b) else {
            return false;
        };
        Self::tables_equal(table_a, table_b, Some("command"))
    }

    /// 마커가 없거나 한쪽만 남은 `[mcp_servers.vox]` 테이블을 제거하고,
    /// `(제거된 테이블 TOML, 나머지 문서)`를 돌려준다. 테이블이 없거나 파싱 불가면 `None`.
    pub fn remove_loose_table(existing: &str) -> Option<(String, String)> {
        let mut doc = existing.parse::<toml_edit::DocumentMut>().ok()?;
        let has_vox = doc
            .get("mcp_servers")
            .and_then(|item| item.as_table_like())
            .and_then(|mcp| mcp.get("vox"))
            .and_then(|item| item.as_table_like())
            .is_some();
        if !has_vox {
            return None;
        }
        let removed = doc
            .get_mut("mcp_servers")
            .and_then(|item| item.as_table_like_mut())
            .and_then(|mcp| mcp.remove("vox"))?;

        if doc
            .get("mcp_servers")
            .and_then(|item| item.as_table())
            .is_some_and(|table| table.is_empty() && table.is_implicit())
        {
            doc.remove("mcp_servers");
        }

        let mut body_doc = toml_edit::DocumentMut::new();
        let mut mcp_table = toml_edit::Table::new();
        let mut clean_item = removed;
        if let Some(table) = clean_item.as_table_mut() {
            table.decor_mut().clear();
        }
        mcp_table.set_implicit(clean_item.is_table());
        mcp_table.insert("vox", clean_item);
        body_doc.insert("mcp_servers", toml_edit::Item::Table(mcp_table));
        let body = Self::strip_marker_lines(&body_doc.to_string())
            .trim()
            .to_string();

        let cleaned = Self::strip_marker_lines(&doc.to_string());
        Some((body, cleaned))
    }

    /// 마커가 없거나 한쪽만 남은 `[mcp_servers.vox]` 테이블을 찾아, 기존 테이블과 짝 잃은 마커 줄을
    /// 정리한 뒤 마커로 감싼 `fragment`를 넣은 전체 텍스트와 이전 테이블 본문을 돌려준다. 테이블이 없으면 `None`.
    pub fn replace_loose_table(existing: &str, fragment: &str) -> Option<(String, String)> {
        let (body, cleaned) = Self::remove_loose_table(existing)?;
        let merged = Self::upsert(&cleaned, fragment);
        Some((body, merged))
    }

    /// 소유권 마커 사이의 내부 조각 (있다면). CRLF는 LF로 정규화한다.
    pub fn owned_fragment(existing: &str) -> Option<String> {
        let (_, after_begin) = Self::find_marker_line(existing, Self::BEGIN, 0)?;
        let (end_start, _) = Self::find_marker_line(existing, Self::END, after_begin)?;
        let inner = &existing[after_begin..end_start];
        let inner = inner
            .strip_suffix("\r\n")
            .or_else(|| inner.strip_suffix('\n'))
            .unwrap_or(inner);
        Some(inner.replace("\r\n", "\n"))
    }

    pub fn has_markers(existing: &str) -> bool {
        Self::owned_block_range(existing).is_some()
    }

    pub fn has_vox_table(existing: &str) -> bool {
        existing
            .parse::<toml_edit::DocumentMut>()
            .ok()
            .and_then(|doc| {
                doc.get("mcp_servers")
                    .and_then(|item| item.as_table_like())
                    .and_then(|mcp| mcp.get("vox"))
                    .and_then(|item| item.as_table_like())
                    .map(|_| ())
            })
            .is_some()
    }

    /// 소유 블록(마커 포함, 그 뒤의 개행문자 하나까지)의 바이트 범위를 돌려준다.
    fn owned_block_range(existing: &str) -> Option<(usize, usize)> {
        let (start, after_begin) = Self::find_marker_line(existing, Self::BEGIN, 0)?;
        let (_, end) = Self::find_marker_line(existing, Self::END, after_begin)?;
        Some((start, end))
    }

    /// `from` 이후에서 앞뒤 공백·CR을 제거했을 때 `marker`와 정확히 일치하는 줄을 찾는다.
    /// `(줄 시작 바이트, 다음 줄 시작 바이트)`를 돌려준다.
    fn find_marker_line(text: &str, marker: &str, from: usize) -> Option<(usize, usize)> {
        let mut offset = from;
        while offset < text.len() {
            let rest = &text[offset..];
            let (raw_line, next_offset) = match rest.find('\n') {
                Some(pos) => (&rest[..pos], offset + pos + 1),
                None => (rest, text.len()),
            };
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if line.trim() == marker {
                return Some((offset, next_offset));
            }
            offset = next_offset;
        }
        None
    }

    fn strip_marker_lines(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut offset = 0;
        while offset < text.len() {
            let rest = &text[offset..];
            let (raw_line, next_offset) = match rest.find('\n') {
                Some(pos) => (&rest[..=pos], offset + pos + 1),
                None => (rest, text.len()),
            };
            let trimmed = raw_line.trim_end_matches(['\r', '\n']).trim();
            if trimmed != Self::BEGIN && trimmed != Self::END {
                out.push_str(raw_line);
            }
            offset = next_offset;
        }
        out
    }

    fn exclusive_vox_table(doc: &toml_edit::DocumentMut) -> Option<&dyn toml_edit::TableLike> {
        let root = doc.as_table();
        if root.len() != 1 {
            return None;
        }
        let mcp = root.get("mcp_servers")?.as_table_like()?;
        if mcp.len() != 1 {
            return None;
        }
        mcp.get("vox")?.as_table_like()
    }

    fn tables_equal(
        a: &dyn toml_edit::TableLike,
        b: &dyn toml_edit::TableLike,
        skip_key: Option<&str>,
    ) -> bool {
        fn entries<'a>(
            table: &'a dyn toml_edit::TableLike,
            skip_key: Option<&str>,
        ) -> std::collections::BTreeMap<&'a str, &'a toml_edit::Item> {
            table
                .iter()
                .filter(|(key, _)| skip_key != Some(*key))
                .collect()
        }
        let map_a = entries(a, skip_key);
        let map_b = entries(b, skip_key);
        map_a.len() == map_b.len()
            && map_a.iter().all(|(key, item_a)| {
                map_b
                    .get(key)
                    .is_some_and(|item_b| Self::items_equal(item_a, item_b))
            })
    }

    fn items_equal(a: &toml_edit::Item, b: &toml_edit::Item) -> bool {
        if let (Some(ta), Some(tb)) = (a.as_table_like(), b.as_table_like()) {
            return Self::tables_equal(ta, tb, None);
        }
        if let (Some(va), Some(vb)) = (a.as_value(), b.as_value()) {
            return Self::values_equal(va, vb);
        }
        if let (Some(aa), Some(ab)) = (a.as_array_of_tables(), b.as_array_of_tables()) {
            return aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab.iter())
                    .all(|(ta, tb)| Self::tables_equal(ta, tb, None));
        }
        a.is_none() && b.is_none()
    }

    fn values_equal(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
        use toml_edit::Value;
        match (a, b) {
            (Value::String(x), Value::String(y)) => x.value() == y.value(),
            (Value::Boolean(x), Value::Boolean(y)) => x.value() == y.value(),
            (Value::Integer(x), Value::Integer(y)) => x.value() == y.value(),
            (Value::Float(x), Value::Float(y)) => x.value() == y.value(),
            (Value::Integer(x), Value::Float(y)) | (Value::Float(y), Value::Integer(x)) => {
                y.value().is_finite() && (*x.value() as f64) == *y.value()
            }
            (Value::Datetime(x), Value::Datetime(y)) => x.value() == y.value(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .zip(y.iter())
                        .all(|(va, vb)| Self::values_equal(va, vb))
            }
            (Value::InlineTable(x), Value::InlineTable(y)) => Self::tables_equal(x, y, None),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_replaces_owned_block_and_keeps_other_entries() {
        let existing = "# BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"/old/path/vox\"\n# END vox-mcp\n\n[mcp_servers.other]\ncommand = \"keep\"";
        let merged = McpTomlConfig::upsert(
            existing,
            "[mcp_servers.vox]\ncommand = \"/Applications/vox.app/Contents/MacOS/vox\"",
        );
        assert!(merged.contains("[mcp_servers.other]"));
        assert!(merged.contains("command = \"keep\""));
        assert!(merged.contains("# BEGIN vox-mcp"));
        assert!(merged.contains("[mcp_servers.vox]"));
    }

    #[test]
    fn upsert_appends_block_when_no_existing_marker() {
        let existing = "[mcp_servers.other]\ncommand = \"keep\"";
        let merged = McpTomlConfig::upsert(existing, "[mcp_servers.vox]\ncommand = \"/bin/vox\"");
        assert!(merged.contains("[mcp_servers.other]"));
        assert!(merged.contains("# BEGIN vox-mcp"));
        assert!(merged.contains("# END vox-mcp"));
    }

    #[test]
    fn remove_owned_strips_only_the_marked_block() {
        let existing = "# BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"x\"\n# END vox-mcp\n\n[mcp_servers.other]\ncommand = \"keep\"";
        let removed = McpTomlConfig::remove_owned(existing);
        assert!(!removed.contains("mcp_servers.vox"));
        assert!(removed.contains("[mcp_servers.other]"));
    }

    #[test]
    fn owned_fragment_returns_inner_text() {
        let existing = "# BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"x\"\n# END vox-mcp\n";
        assert_eq!(
            McpTomlConfig::owned_fragment(existing),
            Some("[mcp_servers.vox]\ncommand = \"x\"".to_string())
        );
    }

    #[test]
    fn has_markers_and_has_vox_table() {
        let with_markers = "# BEGIN vox-mcp\n...\n# END vox-mcp\n";
        assert!(McpTomlConfig::has_markers(with_markers));
        assert!(!McpTomlConfig::has_markers("no markers here"));
        assert!(McpTomlConfig::has_vox_table(
            "[mcp_servers.vox]\ncommand=\"x\""
        ));
        assert!(!McpTomlConfig::has_vox_table("[mcp_servers.other]"));
    }

    #[test]
    fn same_except_command_ignores_only_the_command_line() {
        let a = "[mcp_servers.vox]\ncommand = \"/a\"\nargs = [\"mcp\"]";
        assert!(McpTomlConfig::same_except_command(
            a,
            "[mcp_servers.vox]\ncommand = \"/b\"\nargs = [\"mcp\"]"
        ));
        assert!(!McpTomlConfig::same_except_command(
            a,
            "[mcp_servers.vox]\ncommand = \"/a\"\nargs = [\"mcp\", \"x\"]"
        ));
        assert!(!McpTomlConfig::same_except_command(
            a,
            "[mcp_servers.vox]\ncommand = \"/a\"\nargs = [\"mcp\"]\nenabled = false"
        ));
    }

    #[test]
    fn same_except_command_tolerates_codex_reserializing_the_table() {
        // Codex는 config.toml을 다시 쓰면서 마커를 버리고 키 순서·숫자 표기를 바꾼다.
        let ours = "[mcp_servers.vox]\ncommand = \"/old\"\nargs = [\"mcp\"]\nenabled = true\nstartup_timeout_sec = 15\ntool_timeout_sec = 120";
        let codex = "[mcp_servers.vox]\nenabled = true\ncommand = \"/new\"\nargs = [\"mcp\"]\nstartup_timeout_sec = 15.0\ntool_timeout_sec = 120.0";
        assert!(McpTomlConfig::same_except_command(ours, codex));
        assert!(!McpTomlConfig::same_except_command(
            ours,
            &codex.replace("120.0", "300.0")
        ));
    }

    #[test]
    fn replace_loose_table_swaps_table_and_stray_markers_in_place() {
        let fragment = "[mcp_servers.vox]\ncommand = \"/new\"";
        // END만 남은 경우
        let existing =
            "[a]\nx = 1\n\n[mcp_servers.vox]\ncommand = \"/old\"\n# END vox-mcp\n[z]\ny = 2\n";
        let (body, merged) = McpTomlConfig::replace_loose_table(existing, fragment).unwrap();
        assert_eq!(body, "[mcp_servers.vox]\ncommand = \"/old\"");
        let parsed: toml_edit::DocumentMut = merged.parse().expect("merged must be valid TOML");
        assert_eq!(parsed["a"]["x"].as_integer(), Some(1));
        assert_eq!(parsed["z"]["y"].as_integer(), Some(2));
        assert_eq!(
            parsed["mcp_servers"]["vox"]["command"].as_str(),
            Some("/new")
        );
        assert_eq!(merged.matches(McpTomlConfig::BEGIN).count(), 1);
        assert_eq!(merged.matches(McpTomlConfig::END).count(), 1);
        assert_eq!(merged.matches("[mcp_servers.vox]").count(), 1);
        // BEGIN만 남은 경우
        let existing = "# BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"/old\"\n";
        let (_, merged) = McpTomlConfig::replace_loose_table(existing, fragment).unwrap();
        assert_eq!(
            merged,
            "# BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"/new\"\n# END vox-mcp\n"
        );
        // 테이블이 없으면 None
        assert!(McpTomlConfig::replace_loose_table("[a]\nx = 1\n", fragment).is_none());
    }

    #[test]
    fn handles_crlf_reversed_and_commented_markers() {
        let crlf = "# BEGIN vox-mcp\r\n[mcp_servers.vox]\r\ncommand = \"/bin/vox\"\r\nargs = [\"mcp\"]\r\n# END vox-mcp\r\n[other]\r\nk = 1\r\n";
        assert!(McpTomlConfig::has_markers(crlf));
        assert_eq!(
            McpTomlConfig::owned_fragment(crlf),
            Some("[mcp_servers.vox]\ncommand = \"/bin/vox\"\nargs = [\"mcp\"]".to_string())
        );
        let removed = McpTomlConfig::remove_owned(crlf);
        assert_eq!(removed, "[other]\r\nk = 1\r\n");

        let reversed =
            "# END vox-mcp\n[mcp_servers.vox]\ncommand = \"/bin/vox\"\n# BEGIN vox-mcp\n";
        assert!(!McpTomlConfig::has_markers(reversed));
        assert_eq!(McpTomlConfig::owned_fragment(reversed), None);

        let commented = "# note: # BEGIN vox-mcp\n[mcp_servers.vox]\ncommand = \"/bin/vox\"\n# note: # END vox-mcp\n";
        assert!(!McpTomlConfig::has_markers(commented));
        assert_eq!(McpTomlConfig::owned_fragment(commented), None);
    }

    #[test]
    fn same_except_command_handles_single_quotes_inline_comments_and_float_ints() {
        let a = "[mcp_servers.vox]\ncommand = \"/old/vox\"\nargs = [\"mcp\"]\nenabled = true\nstartup_timeout_sec = 15\n";
        let b = "[mcp_servers.vox]\n# comment\nargs = ['mcp'] # inline\ncommand = '/new/vox'\nstartup_timeout_sec = 15.0\nenabled = true\n";
        assert!(McpTomlConfig::same_except_command(a, b));
        assert!(!McpTomlConfig::same_except_command(
            a,
            &b.replace("15.0", "15.5")
        ));
        assert!(!McpTomlConfig::same_except_command(
            a,
            &format!("{b}\n[extra]\nx = 1\n")
        ));
    }

    #[test]
    fn remove_loose_table_preserves_other_tables_and_comments() {
        let existing = "# top comment\n[mcp_servers.keep]\ncommand = \"keep\"\n\n[mcp_servers.vox]\ncommand = \"/old\"\nargs = [\"mcp\"]\n# END vox-mcp\n\n[other]\n# keep me\nflag = true\n";
        let (body, cleaned) = McpTomlConfig::remove_loose_table(existing).unwrap();
        assert!(McpTomlConfig::same_except_command(
            &body,
            "[mcp_servers.vox]\ncommand = \"/new\"\nargs = [\"mcp\"]"
        ));
        let parsed: toml_edit::DocumentMut =
            cleaned.parse().expect("cleaned must remain valid TOML");
        assert!(parsed
            .get("mcp_servers")
            .and_then(|t| t.get("vox"))
            .is_none());
        assert_eq!(
            parsed["mcp_servers"]["keep"]["command"].as_str(),
            Some("keep")
        );
        assert_eq!(parsed["other"]["flag"].as_bool(), Some(true));
        assert!(cleaned.contains("# top comment"));
        assert!(cleaned.contains("# keep me"));
        assert!(!cleaned.contains(McpTomlConfig::END));
    }
}
