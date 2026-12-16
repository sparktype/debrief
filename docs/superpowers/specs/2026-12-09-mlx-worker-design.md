# MLX 추론 워커 설계 (Python 금지 원칙 개정)

상태: 초안 (2026-12-09). 이전 결정 "Python 런타임 재도입 금지"를 **추론 워커 한정으로** 번복한다. 근거: 같은 머신·같은 문장(96자) 실측에서 Candle F16은 RTF 1.4~1.6(첫 청크 9.5~25초), mlx-audio 8bit는 RTF 0.36·스트리밍 첫 청크 0.75초.

## 경계

- Rust 단일 바이너리 `vox`가 훅·MCP·데몬·큐·재생을 그대로 맡는다. Python은 **추론 워커 하나**(`worker.py`)에만 쓴다.
- Homebrew 포뮬러는 바이너리만 설치하고 `depends_on "uv"` 한 줄을 둔다. 런타임과 모델은 `vox init`이 준비한다.
- `vox install`(호스트 배선)과 `vox init`(런타임+모델)은 분리한다. 복구도 분리한다: `vox init --repair`는 런타임·모델만, `vox install --repair`는 배선만.
- 사용자 노출 문자열은 경어체, 새 소스 파일 첫 줄은 한국어 한 줄 주석.

## 경로 (`VOX_HOME` 기준, 기본 `~`)

| 항목 | 경로 |
|---|---|
| 런타임 루트 | `~/.vox/runtime/` |
| venv | `~/.vox/runtime/venv/` |
| 워커 | `~/.vox/runtime/worker.py` (바이너리에 내장된 `crates/vox-tts/runtime/worker.py`를 기록) |
| 잠금 | `~/.vox/runtime/requirements.lock` (내장 `crates/vox-tts/runtime/requirements.lock`) |
| 런타임 매니페스트 | `~/.vox/runtime/runtime.json` — `{"worker_sha256","lock_sha256","python":"3.12","model_repo","model_revision"}` |
| 모델 | `~/.vox/models/qwen3-tts-mlx/` |

모델 저장소 기본값은 `mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-8bit`이며 **한 곳의 상수**(`MLX_MODEL_REPO`)로 둔다. bf16로 바꿀지는 음질 청취 뒤 결정한다.

## `vox init [--repair]`

1. `uv` 존재 확인(없으면 `runtime/uv_missing`, 경어 안내 `brew install uv`).
2. 디스크 여유 확인(약 5GB 필요).
3. `uv python install 3.12` → `uv venv <venv> --python 3.12`.
4. `uv pip install --require-hashes -r requirements.lock --python <venv>/bin/python`.
5. 워커·잠금·매니페스트 기록.
6. 모델 다운로드: `<venv>/bin/python worker.py download <repo> <dir>` (huggingface_hub 사용, 이어받기).
7. 핸드셰이크: `worker.py serve <dir>`를 띄워 `ready` 이벤트를 기다린 뒤 종료.
- 멱등이다. 이미 정상이면 아무것도 하지 않고 "이미 준비되어 있습니다."를 낸다. `--repair`는 venv와 모델을 검증해 필요한 부분만 다시 만든다.
- 오류 코드: `runtime/uv_missing`, `runtime/disk_space`, `runtime/install_failed`, `runtime/model_download_failed`, `runtime/handshake_failed`. 상세(Debug)는 `last-error.json`에만.
- 런타임이 없으면 데몬은 `runtime/not_initialized`로 파킹하고, 훅은 기존 데몬 다운 안내처럼 `systemMessage`로 "`vox init`을 먼저 실행해 주세요."를 낸다.

## `vox doctor` 항목 추가

`runtime.uv`, `runtime.venv`, `runtime.lock`(내장 잠금 해시 ≠ 매니페스트면 `vox init --repair` 안내), `runtime.model`, `runtime.worker`(핸드셰이크 성공·버전).

## 워커 프로토콜 (v1)

실행: `<venv>/bin/python -I <runtime>/worker.py serve <model_dir>`. 환경 `HF_HUB_OFFLINE=1`. 표준 오류는 로그(Rust는 마지막 몇 줄만 보관). stdin이 닫히면(EOF) 즉시 종료한다 — 데몬이 죽으면 워커도 죽는다. pid 파일로 수명을 판정하지 않는다.

요청(stdin, 한 줄 JSON):
- `{"op":"synthesize","id":N,"text":"…","voice":"sohee","instruct":"…"|null,"speed":0.93,"lang":"korean"}`
- `{"op":"cancel","id":N}` — 읽기 스레드가 취소 플래그를 세운다. 생성 루프는 청크 사이에 확인하고 `done`(cancelled)을 낸다.
- `{"op":"shutdown"}`

이벤트(stdout, 한 줄 JSON):
- `{"event":"ready","protocol":1,"sample_rate":24000,"model":"<repo>"}` — 모델 로드 직후 한 번.
- `{"event":"chunk","id":N,"seq":K,"pcm":"<base64 f32 little-endian mono>"}` — 스트리밍 청크(`streaming_interval` 2.0초 기본).
- `{"event":"done","id":N,"cancelled":false}`
- `{"event":"error","id":N,"code":"…","message":"…"}`

`ready` 전에는 요청을 받지 않는다(콜드 로드 약 18초). 요청은 한 번에 하나(직렬). 환경변수 `VOX_WORKER_FAKE=1`이면 모델 없이 결정적 사인파 청크를 내는 가짜 모드로 동작한다(테스트용, `ready`는 즉시).

`speed`는 모델의 `speed` 인자로 그대로 전달하며 Rust 쪽 WSOLA는 쓰지 않는다(v1). 이 선택의 음질·속도 영향은 검토 대상이다.

## Rust 백엔드 (`MlxBackend`)

`TtsBackend`를 구현한다. 기존 `ResidentService`의 엔진 팩토리 자리에 들어간다(`main.rs`). 워커는 데몬 시작 시 백그라운드로 띄워 `ready`까지 기다린다(그동안 들어온 발화는 대기). 워커가 죽으면 다음 발화에서 한 번 다시 띄우고, 두 번째 실패는 합성 실패로 기록한다(무한 재시작 금지). 발화 텍스트는 기존 `clean_chunk`로 정리한 전체를 한 요청으로 보내고 청크마다 `sink`를 부른다. `sink`가 false면 `cancel`을 보내고 남은 이벤트를 `done`까지 비운다.

## 파일 소유 (병렬 작업 충돌 방지)

- 워커: `crates/vox-tts/runtime/worker.py`, `crates/vox-tts/runtime/requirements.in`, `crates/vox-tts/runtime/requirements.lock`
- 백엔드: `crates/vox-tts/src/mlx_backend.rs`, `crates/vox-tts/src/lib.rs`(export 한 줄), `crates/vox-tts/Cargo.toml`
- init·doctor: `crates/vox-core/src/runtime_init.rs`(신규), `crates/vox-core/src/lib.rs`(export 한 줄), `vox_command.rs`·`diagnostics.rs`·`crates/vox/src/main.rs`의 `init` 배선과 doctor 항목
- 통합(`main.rs`의 엔진 교체, Candle 제거 여부, 문서 개정)은 병렬 작업 이후 별도 단계.

## 개정 1 (2026-12-09, opus 검토 반영 + Candle 제거)

- **Candle 경로 제거.** `QwenEngine`, `qwen_tts`/`candle-*` 의존, WSOLA, 첫 청크 분할(`split_sentences_fast_start`)을 지운다. `clean_chunk`·`detect_language`·`resolve_speaker`만 MLX 쪽으로 옮긴다. `vox install`은 더 이상 모델을 받지 않는다(옛 `ModelInstaller`·`model_manifest`·doctor `model.*` 제거). 모델은 `vox init`만 받는다.
- **문장 사이 쉼.** `PcmBuffer.continues_sentence: bool` 추가(완료). true면 데몬이 문장 사이 쉼을 넣지 않는다. `MlxBackend`는 텍스트를 `TextSplitter`로 문장 단위로 나눠 **문장마다 요청 하나**를 보내고, 각 문장의 첫 청크는 false, 이어지는 스트리밍 청크는 true로 내보낸다.
- **샘플 정화.** 청크 디코딩 직후 `is_finite ? clamp(-1,1) : 0.0`, 빈 청크는 건너뛴다.
- **워커 stderr.** `MlxWorkerCommand`에 `log_path`(기본 `~/Library/Caches/vox/worker.log`, 64KB 넘으면 앞을 버림)를 두고 stderr를 스레드로 읽어 파일에 쓴다. `Stdio::null()` 금지. 핸드셰이크(`vox init`)도 같은 방식으로 stderr를 읽어 파이프가 막히지 않게 하고 실패 시 꼬리를 상세에 붙인다.
- **재시작 백오프.** 연속 2회 spawn·사망 실패가 나면 60초 동안은 spawn하지 않고 즉시 `SynthesisFailed`를 돌려준다. warm-up 실패도 센다. 준비 대기 시간은 120초 하나로 통일한다. `ready`의 `protocol`이 1이 아니면 실패.
- **런타임 미준비 안내.** 데몬은 파킹하며 `runtime/not_initialized`를 `last-error.json`에 기록한다. 훅은 소켓 무응답이고 런타임이 정상이 아닐 때 `vox restart` 대신 "먼저 `vox init`을 실행해 주세요."를 `systemMessage`로 낸다(쿨다운 키 `runtime_not_initialized`). doctor도 같은 경우 `vox init`을 안내한다.
- **`vox init`.** 항상 핸드셰이크한다(명시 명령이라 18초 허용). `--repair`는 핸드셰이크 실패 시 venv·모델을 다시 만든다(다운로드는 이어받기). `uv pip sync`로 잠금과 정확히 일치시킨다. 디스크 확인은 남은 단계가 필요로 하는 만큼만. 성공하면 LaunchAgent가 설치돼 있을 때 데몬을 다시 시작한다.
- **모델 리비전 고정.** `MLX_MODEL_REVISION = "41d3337e8b7f2843a75841595fc14e4b9a7a4b96"`(현재 캐시 스냅샷). `worker.py download <repo> <dir> --revision <sha>`로 `snapshot_download(revision=…)`에 넘기고 매니페스트·`.vox-ready` 마커에 기록한다. bf16 전환은 청취 뒤 이 상수와 저장소만 바꾼다.
- **워커 견고성.** 읽기 스레드는 한 줄의 예외로 죽지 않고(`try/except` 후 계속), 종료 보장은 `finally`의 `os._exit`. 완료된 요청의 cancel id가 집합에 남지 않게 정리한다.
- **파일 소유(개정).** 워커: `worker.py`·`requirements.*`. 백엔드·Candle 제거: `crates/vox-tts/**`, 루트 `Cargo.toml`. vox-core·CLI: `crates/vox-core/**`(단 `tts_backend.rs`의 PcmBuffer와 `vox_daemon.rs`의 쉼 분기는 이미 반영됨), `crates/vox/**`. 문서: `*.md`, `docs/**`.

## 개정 2 (2026-12-09, opus 2차 검토 반영)

- **파킹 오류 코드.** `park_without_socket`은 호출자가 넘긴 코드·메시지만 기록한다(덮어쓰기 금지). 런타임 미준비면 `runtime/not_initialized` + "먼저 `vox init`을 실행해 주세요.", 런타임이 정상인데 시작 실패면 `daemon/start_failed`와 기존 재시작 안내.
- **신규 사용자 흐름.** `vox install`·MCP `install`은 런타임이 정상이 아니면 설치 완료 음성을 건너뛰고(`chime_unavailable`을 남기지 않음) "다음으로 `vox init`을 실행해 주세요."를 결과에 포함한다. 스킬 원본(`embedded_templates.rs`)과 `plugins/vox/skills`도 같은 안내를 담는다(계약 테스트로 동기화).
- **파킹 중 재등록 금지.** 런타임 미준비로 파킹한 데몬(프로세스 살아 있고 소켓 없음, last-error가 `runtime/not_initialized`)은 `vox install`이 LaunchAgent를 다시 등록하지 않는다(BTM 속도 제한 회피).
- **워커 파일 자동 갱신.** 데몬 시작 시 venv·모델·잠금은 정상이고 `worker.py`만 내장본과 다르면 데몬이 내장본을 다시 써서 매니페스트를 갱신하고 그대로 시작한다(네트워크 없음). `vox init`은 실제로 고친 것이 있으면 "준비를 마쳤습니다." 계열 문구를 쓰고, 성공 시 `daemon`·`runtime` 컴포넌트의 파킹 오류를 지운다.
- **멈춘 워커.** 요청의 첫 이벤트 대기는 30초(이후 이벤트 간격은 120초 유지). 재시도 금지는 발화가 아니라 **문장 단위**: 앞 문장이 재생됐어도 다음 문장 시작 전 사망이면 그 문장은 한 번 재시도한다.
- **문장 중간 쉼.** 길이 초과(160자)나 줄바꿈으로 잘린 조각은 첫 청크도 `continues_sentence: true`. 진짜 문장 경계의 첫 청크만 false.
- **모델 강제 재다운로드.** `worker.py download <repo> <dir> --revision <sha> [--force]`. `--force`면 `snapshot_download(force_download=True)`. `vox init --repair`가 핸드셰이크 실패 후 재구축할 때 사용한다.
- **워커 수명.** 읽기 스레드는 모델 로드 전에 시작해 로드 중에도 EOF면 즉시 종료한다. id는 bool을 거부한다(int 또는 str만).
- **진단.** `vox status`에 런타임 한 줄(준비됨 / 준비 안 됨 → `vox init`). 훅은 소켓이 죽었을 때만 런타임을 검사한다. doctor는 옛 Candle 모델 디렉터리(`~/.vox/models/qwen3-tts-1.7b-customvoice`)가 있으면 경로와 크기를 알리고 지워도 된다고 **안내만** 한다(자동 삭제 금지, 사용자 결정 2026-12-09).
