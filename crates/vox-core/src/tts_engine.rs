// TTS 엔진(Qwen3·Ming·Supertonic)별 모델 위치·목소리 목록·목소리 이름 변환

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::runtime_init::{RuntimePaths, MLX_MODEL_REPO, MLX_MODEL_REVISION, MODEL_BYTES};

const READY_MARKER: &str = ".vox-ready";
const GIB: u64 = 1024 * 1024 * 1024;

/// Qwen 화자 목록(이름순, `vox ui` 순환 순서).
const QWEN_VOICES: [&str; 9] = [
    "aiden", "dylan", "eric", "ono_anna", "ryan", "serena", "sohee", "uncle_fu", "vivian",
];
const MING_VOICES: [&str; 5] = [
    "US_Emma",
    "US_James",
    "UK_George",
    "UK_Charlotte",
    "US_Stella",
];
const SUPERTONIC_VOICES: [&str; 10] = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];
/// 레거시 별칭 F1–M5 → Qwen 화자 (vox-tts `resolve_speaker`와 같은 표).
const QWEN_ALIASES: [(&str, &str); 10] = [
    ("f1", "sohee"),
    ("f2", "serena"),
    ("f3", "vivian"),
    ("f4", "ono_anna"),
    ("f5", "sohee"),
    ("m1", "ryan"),
    ("m2", "aiden"),
    ("m3", "eric"),
    ("m4", "dylan"),
    ("m5", "uncle_fu"),
];
/// Qwen 화자 → (Supertonic, Ming). 세션마다 도는 도우미 목소리가 엔진을 바꿔도 성별·결을 유지하게 한다.
const FROM_QWEN: [(&str, &str, &str); 9] = [
    ("sohee", "F1", "US_Emma"),
    ("serena", "F2", "UK_Charlotte"),
    ("vivian", "F3", "US_Stella"),
    ("ono_anna", "F4", "US_Emma"),
    ("ryan", "M1", "US_James"),
    ("aiden", "M2", "UK_George"),
    ("eric", "M3", "US_James"),
    ("dylan", "M4", "UK_George"),
    ("uncle_fu", "M5", "US_James"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TtsEngine {
    #[default]
    Qwen,
    Ming,
    Supertonic,
}

/// 내려받을 모델 저장소와 고정 리비전.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineModel {
    pub repo: &'static str,
    pub revision: &'static str,
    /// Sum of siblings[].size from the Hugging Face revision API (?blobs=true).
    /// Update with the pinned revision. This excludes runtime and cache space.
    pub snapshot_bytes: u64,
}

impl<'de> Deserialize<'de> for TtsEngine {
    /// 모르는 값은 설정 파일 전체를 깨지 않고 qwen으로 본다.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::from_name(&String::deserialize(deserializer)?))
    }
}

pub fn format_bytes(bytes: u64) -> String {
    match bytes {
        0..=999 => format!("{bytes} B"),
        1_000..=999_999 => format!("{:.1} KB", bytes as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

impl TtsEngine {
    pub const ALL: [TtsEngine; 3] = [TtsEngine::Qwen, TtsEngine::Ming, TtsEngine::Supertonic];

    pub fn from_name(name: &str) -> Self {
        match name {
            "ming" => TtsEngine::Ming,
            "supertonic" => TtsEngine::Supertonic,
            _ => TtsEngine::Qwen,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TtsEngine::Qwen => "qwen",
            TtsEngine::Ming => "ming",
            TtsEngine::Supertonic => "supertonic",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TtsEngine::Qwen => "Qwen3",
            TtsEngine::Ming => "Ming",
            TtsEngine::Supertonic => "Supertonic",
        }
    }

    pub fn model(self) -> EngineModel {
        match self {
            TtsEngine::Qwen => EngineModel {
                repo: MLX_MODEL_REPO,
                revision: MLX_MODEL_REVISION,
                snapshot_bytes: 3_080_141_538,
            },
            TtsEngine::Ming => EngineModel {
                repo: "mlx-community/Ming-3.0-tts-0.5B-8bit",
                revision: "d0d1da6f627e4b3f20cc2db6ba4aee86d45343ad",
                snapshot_bytes: 1_617_181_518,
            },
            // supertonic 1.3.1 패키지가 고정한 리비전과 같다.
            TtsEngine::Supertonic => EngineModel {
                repo: "Supertone/supertonic-3",
                revision: "724fb5abbf5502583fb520898d45929e62f02c0b",
                snapshot_bytes: 403_513_201,
            },
        }
    }

    pub fn download_size(self) -> String {
        format_bytes(self.model().snapshot_bytes)
    }

    /// Count model files and in-flight Hub files, excluding metadata and symlinks.
    pub fn downloaded_bytes(self, home: &Path) -> u64 {
        fn count(dir: &Path, cache: bool) -> u64 {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return 0;
            };
            let mut total = 0u64;
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let path = entry.path();
                let bytes = if kind.is_dir() {
                    count(&path, cache || entry.file_name() == ".cache")
                } else if kind.is_file()
                    && entry.file_name() != READY_MARKER
                    && (!cache || path.extension().is_some_and(|ext| ext == "incomplete"))
                {
                    entry.metadata().map_or(0, |meta| meta.len())
                } else {
                    0
                };
                total = total.saturating_add(bytes);
            }
            total
        }
        count(&self.model_directory(home), false).min(self.model().snapshot_bytes)
    }

    /// 내려받기 전 디스크 여유 확인에 쓰는 대략의 크기.
    pub fn model_bytes(self) -> u64 {
        match self {
            TtsEngine::Qwen => MODEL_BYTES,
            TtsEngine::Ming => 2 * GIB,
            TtsEngine::Supertonic => GIB,
        }
    }

    pub fn model_directory(self, home: &Path) -> PathBuf {
        match self {
            TtsEngine::Qwen => RuntimePaths::for_home(home).model_directory,
            TtsEngine::Ming => home.join(".vox/models/ming-3-0-tts-mlx"),
            TtsEngine::Supertonic => home.join(".vox/models/supertonic-3"),
        }
    }

    fn marker(self) -> String {
        let model = self.model();
        format!("{}@{}", model.repo, model.revision)
    }

    pub fn model_ready(self, home: &Path) -> bool {
        std::fs::read_to_string(self.model_directory(home).join(READY_MARKER))
            .is_ok_and(|text| text.trim() == self.marker())
    }

    pub fn mark_model_ready(self, home: &Path) -> std::io::Result<()> {
        let directory = self.model_directory(home);
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join(READY_MARKER), self.marker())
    }

    pub fn voices(self) -> &'static [&'static str] {
        match self {
            TtsEngine::Qwen => &QWEN_VOICES,
            TtsEngine::Ming => &MING_VOICES,
            TtsEngine::Supertonic => &SUPERTONIC_VOICES,
        }
    }

    /// 워커에 넘길 qwen 외 엔진과 모델 폴더. 모델이 준비된 것만(데몬은 내려받지 않는다).
    pub fn ready_extra_engines(home: &Path) -> Vec<(TtsEngine, PathBuf)> {
        Self::ALL
            .into_iter()
            .filter(|engine| *engine != TtsEngine::Qwen && engine.model_ready(home))
            .map(|engine| (engine, engine.model_directory(home)))
            .collect()
    }

    /// 이 엔진이 받는 목소리 이름으로 바꾼다. 다른 엔진의 이름은 가까운 목소리로, 모르는 이름은 기본 목소리로.
    pub fn resolve_voice(self, requested: &str) -> &'static str {
        if let Some(own) = self.voices().iter().find(|v| **v == requested) {
            return own;
        }
        let lower = requested.trim().to_ascii_lowercase();
        let qwen = QWEN_VOICES
            .iter()
            .find(|v| **v == lower)
            .copied()
            .or_else(|| {
                QWEN_ALIASES
                    .iter()
                    .find(|(a, _)| *a == lower)
                    .map(|(_, q)| *q)
            });
        let mapped = qwen.and_then(|q| FROM_QWEN.iter().find(|(name, _, _)| *name == q));
        match self {
            TtsEngine::Qwen => qwen.unwrap_or("sohee"),
            TtsEngine::Supertonic => mapped.map_or("F1", |(_, s, _)| s),
            TtsEngine::Ming => mapped.map_or("US_Emma", |(_, _, m)| m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_serialize_lowercase_and_unknown_falls_back_to_qwen() {
        assert_eq!(serde_json::to_string(&TtsEngine::Ming).unwrap(), "\"ming\"");
        let parsed: TtsEngine = serde_json::from_str("\"supertonic\"").unwrap();
        assert_eq!(parsed, TtsEngine::Supertonic);
        assert_eq!(TtsEngine::from_name("nano"), TtsEngine::Qwen);
    }

    #[test]
    fn each_engine_has_a_pinned_model_in_its_own_directory() {
        let home = std::path::Path::new("/h");
        let mut directories = std::collections::HashSet::new();
        for engine in TtsEngine::ALL {
            let model = engine.model();
            assert_eq!(model.revision.len(), 40, "{engine:?}");
            assert!(directories.insert(engine.model_directory(home)));
        }
        assert_eq!(
            TtsEngine::Qwen.model_directory(home),
            crate::runtime_init::RuntimePaths::for_home(home).model_directory
        );
        assert_eq!(
            TtsEngine::Ming.model().repo,
            "mlx-community/Ming-3.0-tts-0.5B-8bit"
        );
        assert_eq!(TtsEngine::Supertonic.model().repo, "Supertone/supertonic-3");
    }

    #[test]
    fn snapshot_size_and_local_bytes_exclude_metadata() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(TtsEngine::Qwen.download_size(), "3.08 GB");
        assert_eq!(TtsEngine::Ming.download_size(), "1.62 GB");
        let engine = TtsEngine::Supertonic;
        assert_eq!(engine.download_size(), "403.5 MB");
        assert_eq!(engine.downloaded_bytes(home.path()), 0);
        let root = engine.model_directory(home.path());
        let cache = root.join(".cache/huggingface/download");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("weights.incomplete"), [0; 100]).unwrap();
        std::fs::write(cache.join("weights.metadata"), [0; 50]).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();
        engine.mark_model_ready(home.path()).unwrap();
        assert_eq!(engine.downloaded_bytes(home.path()), 102);
    }

    #[test]
    fn model_is_ready_only_with_the_matching_marker() {
        let home = tempfile::tempdir().unwrap();
        assert!(!TtsEngine::Ming.model_ready(home.path()));
        TtsEngine::Ming.mark_model_ready(home.path()).unwrap();
        assert!(TtsEngine::Ming.model_ready(home.path()));
        std::fs::write(
            TtsEngine::Ming
                .model_directory(home.path())
                .join(".vox-ready"),
            "other@rev",
        )
        .unwrap();
        assert!(!TtsEngine::Ming.model_ready(home.path()));
    }

    #[test]
    fn only_ready_non_qwen_engines_are_handed_to_the_worker() {
        let home = tempfile::tempdir().unwrap();
        assert!(TtsEngine::ready_extra_engines(home.path()).is_empty());
        TtsEngine::Qwen.mark_model_ready(home.path()).unwrap();
        TtsEngine::Supertonic.mark_model_ready(home.path()).unwrap();
        assert_eq!(
            TtsEngine::ready_extra_engines(home.path()),
            vec![(
                TtsEngine::Supertonic,
                TtsEngine::Supertonic.model_directory(home.path())
            )]
        );
    }

    #[test]
    fn every_engine_voice_is_an_allowed_voice_id() {
        for engine in TtsEngine::ALL {
            for voice in engine.voices() {
                assert!(
                    crate::voice_catalog::VoiceCatalog::allowed_voice_ids().contains(*voice),
                    "{voice}"
                );
            }
        }
    }

    #[test]
    fn voices_keep_their_own_names_and_map_others() {
        assert_eq!(TtsEngine::Qwen.resolve_voice("ryan"), "ryan");
        assert_eq!(TtsEngine::Qwen.resolve_voice("M1"), "ryan");
        assert_eq!(TtsEngine::Qwen.resolve_voice("US_Emma"), "sohee");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("M3"), "M3");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("serena"), "F2");
        assert_eq!(TtsEngine::Supertonic.resolve_voice("unknown"), "F1");
        assert_eq!(TtsEngine::Ming.resolve_voice("UK_George"), "UK_George");
        assert_eq!(TtsEngine::Ming.resolve_voice("ryan"), "US_James");
        assert_eq!(TtsEngine::Ming.resolve_voice("vivian"), "US_Stella");
        assert_eq!(TtsEngine::Ming.resolve_voice("whatever"), "US_Emma");
        for engine in TtsEngine::ALL {
            for voice in engine.voices() {
                assert_eq!(engine.resolve_voice(voice), *voice, "{engine:?}");
            }
        }
    }
}
