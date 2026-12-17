# 언어별 TTS 모델 선택 (Qwen3 · Ming · Supertonic) 설계

2026-12-17 · 승인됨 (구현은 `2026-12-17-settings-ui-design.md` 다음)

## 의도

사용자는 Ming-3.0-tts의 **명확한 발음**을 영어에 쓰고 싶어 한다(영어 듣기 모드). 한국어는 계속 다른 모델로 듣고 싶고, 어떤 모델이 나은지는 직접 골라 보고 싶다. 그래서 **언어마다 모델과 목소리를 고르게** 하고, 후보에 Qwen3-TTS(현재), Ming-3.0-tts 0.5B, Supertonic 3을 둔다. 모델 다운로드는 고른 뒤 **재시작할 때** 화면에 보이게 받는다.

## 근거 (2026-12-17 측정·조사)

- 이 Mac에서 Ming 0.5B 8bit(실험용 포팅) 워밍업 뒤 RTF 0.55–0.58, 모델 로드 1.8초, 첫 합성 4.4초. 문장 하나를 다 만든 뒤 소리가 나와 첫 소리는 약 2–2.7초(Qwen p50 1.0초). 데몬이 문장 N을 재생 버퍼에 넣은 뒤 N+1을 합성하므로 RTF < 1이면 문장 사이 멈춤은 거의 없다.
- vox가 고정한 mlx-audio 0.6.10에 Ming dense(0.5B) 지원이 들어 있다(PR #1047, 2026-10-19 병합, `mlx_audio/tts/models/dense`). 실험에 쓴 `vanch007/mlx-Ming-3.0-tts`는 라이선스가 없어 쓰지 않는다.
- Supertonic 3: 공식 PyPI `supertonic`(ONNX Runtime), 모델 약 400MB, 한국어 지원, 목소리 F1–F5·M1–M5, 44.1 kHz. 일부 미러에 프로젝트 중단 문구가 있으나 공식 저장소에서 확인되지 않았다.

## 목표

- 한국어 모델·한국어 목소리·영어 모델·영어 목소리를 `vox ui`의 음성 탭에서 고른다(CLI 설정 명령은 없앤다).
- 문장마다 언어를 판별해 그 언어의 모델·목소리로 합성한다.
- 고른 모델이 없으면 `vox restart`(및 `vox ui`의 `r`)가 재시작 전에 진행 상황을 보이며 받는다.
- 기본값은 지금과 같다(한국어·영어 모두 Qwen). 설정을 건드리지 않은 사용자는 아무것도 바뀌지 않는다.

## 비목표

- Ming Tiny 7.9B, 목소리 복제, 한국어·영어 외 언어별 모델 선택(일본어·중국어 등은 늘 Qwen).
- Rust 쪽 ONNX Runtime(`ort`)·Candle 재도입. Supertonic은 Python 워커 안에서만 돈다.
- 데몬 프로세스 안에서의 다운로드(백그라운드라 진행이 안 보인다).

## 실패로 보는 것

- 기본 설정 사용자의 첫 소리 지연·동작이 바뀌는 것.
- 고른 모델이 없거나 받기에 실패해 **소리가 아예 안 나는** 것(반드시 Qwen으로 대체).
- 데몬이 몰래 네트워크를 쓰는 것.

## 접근 (사용자가 A 선택)

| 안 | 장단점 |
|----|--------|
| **A. 워커 하나에 세 엔진 (선택)** | 지금 `worker.py`·venv·`requirements.lock` 하나 유지. 요청의 `engine`으로 분기하고 모델은 처음 쓸 때 올린다. 위험은 의존성 충돌 — 첫 작업에서 함께 잠가 보고 실패하면 B로 |
| B. 엔진마다 워커·venv | 충돌·장애 격리. 대신 venv 여러 개(디스크 여유 9 GB), 데몬의 워커 관리가 커진다 |
| C. 옛 Rust ONNX Supertonic 백엔드 부활 | 추론 경로가 Rust·Python 둘로 갈리고 바이너리에 `ort`가 들어온다 |

## 규칙 개정

`CLAUDE.md`·`DEVELOPER.md`의 "Supertonic 3 / ONNX Runtime 재도입 금지"를 다음으로 바꾼다: **Supertonic 3은 추론 워커(`worker.py`) 안의 Python 의존성(`supertonic`, `onnxruntime`)으로만 허용한다. Rust 쪽 `ort`·Candle·WSOLA는 계속 금지.** 근거는 이 문서.

## 설계

### 설정 (`~/.vox/config.json`)

- 새 필드 `koreanEngine`, `englishEngine`: `"qwen" | "ming" | "supertonic"`, 기본 `"qwen"`. 알 수 없는 값은 로드 때 `qwen`으로 본다(설정 파일 전체를 깨지 않는다).
- 목소리는 기존 필드를 쓴다: 한국어 = `companionVoice`(없으면 세션 순환), 영어 = `englishVoice`(`rotate` 포함).
- 목소리 목록은 엔진마다 다르다.
  - qwen: `sohee`·`ryan`·`aiden`·`serena`·`vivian`·`eric`·`dylan`·`ono_anna`·`uncle_fu`(+레거시 별칭 F1–M5)
  - ming: mlx-audio Ming dense가 받는 내장 목소리 중 영어용(`US_Emma`·`UK_George` 등 — 정확한 목록은 빌더가 mlx-audio에서 확인)
  - supertonic: `F1`–`F5`, `M1`–`M5`(진짜 Supertonic 목소리)
- `F1`–`M5`는 엔진 문맥으로 해석한다: supertonic이면 그대로, qwen이면 지금처럼 Qwen 화자 별칭.
- 고른 목소리가 그 엔진 목록에 없으면(엔진을 바꾼 직후 등) 그 엔진의 첫 목소리 또는 순환을 쓴다. 저장된 값은 바꾸지 않는다.

### 언어 라우팅

- 영어 엔진·영어 목소리는 **영어 듣기 모드(`english: true`)일 때만** 쓴다(사용자 결정). 영어 듣기 모드가 꺼져 있으면 모든 문장을 한국어 엔진·목소리로 읽어 한 발화 안에서 목소리가 바뀌지 않는다.
- 영어 듣기 모드일 때 문장마다 `detect_language`: 한글이 있으면 한국어 엔진, 가나·한자면 qwen, 그 밖(라틴)은 영어 엔진.
- 지금 영어 듣기 모드의 `englishVoice` 경로(`VoiceCatalog::english_companion_voice`)는 영어 엔진의 목소리 선택으로 통합한다.

### 표현 매핑

- qwen: 지금처럼 `instruct`(emotion·tone·nightWhisper)와 `speed`.
- ming: mlx-audio Ming dense의 지시 형식에 emotion·tone을 넣는다(지원 형식은 빌더가 확인. 넣을 수 없으면 버리고 기록).
- supertonic: `instruct`는 무시, `speed`만 전달.

### 워커 프로토콜 (버전 2)

- `synthesize`에 `engine` 필드 추가(없으면 `qwen` — 옛 데몬 호환은 필요 없다. 데몬이 시작할 때 `worker.py`를 내장본으로 다시 쓰므로 둘은 항상 같은 버전).
- 엔진마다 출력 샘플레이트가 다르다(qwen 24 kHz, ming·supertonic 44.1 kHz). `chunk`에 `sample_rate`를 싣고, Rust는 그 값으로 `PcmBuffer`를 만든다(`AudioPlayer`는 이미 버퍼별로 리샘플한다).
- 모델은 엔진별로 처음 쓸 때 올리고 계속 들고 있는다. 없는 모델을 요청받으면 `error` 코드 `model_missing`.
- `ready` 핸드셰이크는 qwen만 확인한다(기본 엔진).

### 모델 저장·다운로드

- 저장 위치: `~/.vox/models/qwen3-tts-mlx/`(현재), `~/.vox/models/ming-3-0-tts-mlx/`, `~/.vox/models/supertonic-3/`. 각각 저장소·리비전 상수 한 곳씩(기존 `MLX_MODEL_REPO`·`MLX_MODEL_REVISION`과 같은 방식)과 완료 표시 파일.
  - ming: `mlx-community/Ming-3.0-tts-0.5B-8bit`(리비전은 빌더가 고정)
  - supertonic: `Supertone/supertonic-3`(리비전 고정, `~/.cache` 자동 다운로드는 쓰지 않고 이 경로를 넘긴다)
- `vox init`: 지금처럼 런타임 + qwen 모델만. 잠금 파일에는 세 엔진의 의존성이 모두 들어가므로 venv는 하나.
- `vox restart` 순서: 설정에서 쓰는 엔진 중 모델이 없는 것을 찾는다 → 디스크 여유 확인 → 기존 다운로더(이어받기·미러 재시도)로 진행 상황을 출력하며 받는다 → 데몬 재시작. 받기에 실패해도 재시작은 하고, 경어 문구와 오류 코드 `runtime/model_download_failed`를 남긴다.
- `vox ui`의 `r`은 이미 `run_restart`를 부르므로 같은 경로를 탄다.
- 데몬은 네트워크를 쓰지 않는다. 고른 엔진의 모델이 없으면 그 문장을 qwen으로 읽고 `last-error.json`에 `runtime/model_missing`(엔진 이름 포함)을 남긴다.

### CLI · 화면

- `vox ui` 음성 탭: 한국어 모델 · 한국어 목소리 · 영어 모델 · 영어 목소리. 모델이 없으면 값 옆에 "재시작 때 받음". 목소리 순환은 그 엔진 목록 안에서. `p` 미리 듣기는 선택한 줄의 언어·엔진·목소리로.
- `vox status`·`vox ui` 상태 박스의 "모델" 줄은 쓰는 엔진들과 준비 여부를 보인다. `vox doctor`는 `runtime.model.<engine>`을 쓰는 엔진에 대해서만 본다.
- MCP `speak`의 `voice` 검증은 엔진 목록의 합집합으로 넓힌다(그 문장의 엔진에 없으면 위 대체 규칙).

### 빌더 검토 뒤 정한 것 (내 판단, 사용자 확인 대상)

- 섞인 문장: 한글이 하나라도 있으면 한국어 엔진. "vox를 재시작합니다"는 한국어로 읽는다. 비율 계산은 하지 않는다.
- 속도: 영어 듣기 모드면 지금처럼 모든 발화를 `englishSpeed`로, 발음 사전은 건너뛴다. 엔진마다 받는 속도 범위로 잘라서 넘긴다.
- 미리 올리기: 워커는 `ready` 뒤 백그라운드에서 설정에 있는 qwen 외 엔진도 올린다(기존 `warm_up_in_background`와 같은 자리). 그 엔진을 쓰는 사용자만 메모리를 더 쓴다.
- 실패 대체: qwen 외 엔진이 모델 없음뿐 아니라 합성 오류로 실패해도 그 문장은 qwen의 기본 목소리로 다시 읽는다. 워커 사망 재시작 규칙(연속 2회면 60초 쉼)은 워커가 하나라 그대로 둔다.
- 엔진을 바꿨을 때 저장된 목소리가 새 엔진 목록에 없으면 그 엔진의 기본(한국어는 순환, 영어는 첫 목소리)으로 바꿔 저장한다. 화면에 무효 목소리가 보이지 않게 하려는 것이다.
- 다운로드는 `vox restart`(와 `vox ui`의 `r`)에서만. `vox init`·`vox init --repair`·`vox install`은 qwen 외 모델을 받지도 고치지도 않는다.
- 디스크: `VENV_BYTES`를 늘린 잠금 기준으로 다시 잡고, `vox restart`의 다운로드 전 확인은 모델별 크기 상수로 한다. `onnxruntime` arm64 휠은 사용자가 Supertonic을 넣기로 한 결정에 따라 받아들인다.
- Supertonic이 문장 전체만 돌려주면 `chunk` 하나로 보낸다.

## 첫 작업 (확인 실험)

1. `requirements.in`에 `supertonic`·`onnxruntime`을 더해 `uv pip compile --generate-hashes`가 mlx-audio 0.6.10과 함께 풀리는지. 안 풀리면 멈추고 방법 B를 사용자와 다시 정한다.
2. 그 venv에서 mlx-audio로 Ming 0.5B 8bit 영어 한 문장, `supertonic`으로 한국어 한 문장을 만들어 들어 보고 RTF를 잰다. Ming이 mlx-audio에서 스트리밍을 하는지도 본다.

## 빌더에게 맡김

- Ming 내장 목소리 목록과 지시 형식, Supertonic Python API의 모델 경로·속도 인자 이름.
- 두 리비전 해시, 디스크 여유 계산(모델별 크기 상수).
- 엔진별 지연 기록(`latency.jsonl`에 엔진 이름 추가 여부).
- 문구(경어체).
