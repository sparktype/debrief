# 컨텍스트 노트

## 2026-11-29 결정
- 실행 경로는 사용자 결정으로 `/opt/homebrew/bin/debrief`. Cellar 경로(버전 포함)는 `brew cleanup`에 지워지므로 배선에 쓰지 않는다.
- 소스 빌드는 `/opt/homebrew/bin`에 둘 수 없으므로 `~/.local/bin` 복사를 남긴다(가정: 개발 흐름 `./target/release/debrief install --repair` 유지).
- 설정은 `config.json` 한 파일에 그대로 둔다(mute·mode 같은 상태를 나누지 않음, 사용자 결정).
- 모델도 `~/.debrief/models`(사용자 결정). 소켓·세션·권한·매니페스트는 실행 상태라 Application Support에 둔다. 소켓을 옮기면 떠 있는 옛 MCP 프로세스가 끊긴다.
- 이동은 `install`에서만 한다. 훅·MCP는 install 전까지 옛 `~/.local/bin` 바이너리(옛 경로)로 돌기 때문에 그 사이 다른 명령이 옮기면 옛 데몬이 모델을 잃는다.
- Homebrew 실행 파일(`/opt/homebrew/bin/debrief` 심볼릭 링크)은 brew 소유라 chmod·삭제하지 않는다. digest는 재시작 판단용으로만 매니페스트에 남긴다.
- 훅 경로가 바뀌면 지금 installer는 옛 항목을 남기고 새 항목을 더해 중복이 생긴다. 이전 소유 digest와 다른 항목은 지운다.
- Claude는 `~/.claude.json`의 MCP 항목에 `type`·`env`를 덧붙여 사용자 수정으로 보존된다. 설치 기록이 있고 `args == ["mcp"]`이며 command가 이전 debrief 경로면 command만 고친다.
- Codex 훅 명령이 바뀌므로 `/hooks` 재검토가 한 번 필요하다(trusted_hash는 쓰지 않는 기존 정책 유지).
- `brew upgrade`만으로는 떠 있는 데몬이 옛 바이너리로 돈다. `debrief restart`(스킬이 바뀐 릴리즈는 `install --repair`) 안내.
