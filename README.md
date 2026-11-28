# HEXA

HEXA는 언어 모델에 과제를 맡기고 결과 파일을 수집하는 Windows x64용 실험 실행기입니다. 같은 과제에서 프롬프트를 전달하는 방식, 모델, 실행 환경을 바꿔 실험할 수 있습니다. 실행마다 입력에 사용한 패키지, 모델·도구 호출 기록, 제출 파일과 SHA-256을 남깁니다.

GUI는 한국어와 영어를 지원하며, 명령줄에서 실행을 자동화할 때는 함께 제공하는 `hexa-cli.exe`를 사용합니다. [Windows 배포본 다운로드](https://github.com/gyomoo0424/HEXA/releases/latest)

## 첫 실행

1. 릴리스의 **Assets**에서 파일명이 `-windows-x64.zip`으로 끝나는 ZIP을 내려받아 쓰기 가능한 폴더에 압축을 모두 풉니다.
2. 압축을 푼 폴더에서 `HEXA.exe`를 엽니다. **새 실행**의 기본 예제는 저장된 모델 응답을 재생하므로 API 키와 Docker 없이 작동합니다.
3. **사전 점검**을 누르고 통과하면 **실행 시작**을 선택합니다. 완료 후 **산출물 열기**에서 예제가 제출한 파일을 확인할 수 있습니다.

표시 언어는 **설정 → 표시 언어**에서 변경합니다. 배포 ZIP에는 `docs/USER_GUIDE.md`(한국어)와 `docs/USER_GUIDE_EN.md`(English)가 들어 있습니다.

## 실제 모델로 과제 실행

OpenAI, Anthropic, Gemini 모델을 사용할 때는 해당 공급사의 API 키와 Linux 컨테이너를 실행할 수 있는 로컬 Docker 엔진 및 Docker CLI가 필요합니다. v1.0.0의 기본 `docker` 환경은 다음 이미지로 실행합니다. [환경 설정](environments/docker.toml)

```powershell
docker pull --platform linux/amd64 python@sha256:4a68d3169325c47e1bafbb86425220f03fbdff6f079a419e8d39407183288217
```

1. **설정 → 공급사 API 키**에서 공급사를 선택하고 API 키를 입력한 뒤 **키 설정 또는 교체**를 누릅니다. 여기에 입력한 키는 현재 세션 동안 사용합니다. 모델 프로필에 지정한 환경 변수로도 키를 제공할 수 있습니다.
2. **새 실행**에서 과제, 프로토콜, `docker` 실행 환경과 모델을 선택합니다. 예를 들어 `single` 프로토콜은 과제 원문을 한 단계로 전달합니다. 파일을 읽거나 만드는 데 도구를 사용하면 한 단계에서도 모델을 여러 번 호출할 수 있습니다. [단일 단계 프로토콜](protocols/single/protocol.toml)
3. **입력·출처·실행 예산**에서 프롬프트와 시간·호출·토큰 한도를 확인합니다. **사전 점검**을 통과한 뒤 요금 발생에 동의하고 **실행 시작**을 누릅니다.

## 연구 프로젝트와 결과

일반 과제는 **과제 → 새 과제**에서 사용자 프롬프트, 참조 파일, 제출 형식을 지정해 등록합니다. 연구 프로젝트가 있는 경우에는 **설정 → 연구 프로젝트 폴더 → 프로젝트 열기**로 연결합니다. **과제 → 연구 프로젝트에서 가져오기**에서 시나리오를 고르고 **검증 후 시나리오 등록**을 누르면, 프로젝트의 `08_Provenance/generation-allowlist.json`에 등재된 생성용 입력을 파일 크기와 해시로 확인합니다. 전문가 산출물과 채점 기준은 실행 후 평가에 사용합니다.

연구 과제를 실행할 때는 **새 실행 → 연구 프로젝트**에서 실제 모델을 선택하고, 실험 유형을 **파일럿** 또는 **본실험**으로 설정합니다. **이름과 반복 번호 제안**은 같은 실험 조건의 다음 번호를 표시합니다. 모의 모델 실행은 개발 기록으로 분류합니다.

**실행 기록**에서 각 실행의 상태, 사용량, 제출 파일을 확인할 수 있습니다. 실제 모델의 원본 기록은 설치 폴더의 `runs/RUN-<UUID>/`에, 수집한 파일은 그 아래 `artifacts/`에 저장됩니다. 연구 프로젝트의 `05_Experiments/Pilot/`와 `05_Experiments/Main/`에는 원본 실행을 가리키는 인덱스가 생깁니다. 제출 파일의 내용은 해당 과제의 평가 절차에 따라 확인합니다.

## 소스 빌드와 검증

Windows x64에서 MSVC C++ 빌드 도구와 Windows SDK를 설치한 뒤 저장소에 지정된 Rust 도구 체인으로 빌드합니다. [Rust 도구 체인](rust-toolchain.toml)

```powershell
cargo build --release --locked
```

의존성을 미리 받아 둔 환경에서는 `cargo build --release --locked --offline`으로 빌드할 수 있습니다. 기본 출력 경로는 `target/release/HEXA.exe`와 `target/release/hexa-cli.exe`입니다. 실행할 때는 배포본의 `VERSION.json`과 `tasks`, `protocols`, `environments`, `models`, `configs`를 두 실행 파일과 같은 폴더에 둡니다.

`scripts/verify.ps1`은 포맷, 타입 검사, Clippy, 일반 테스트, Docker 통합 테스트, 릴리스 빌드를 차례로 실행합니다. Docker 시험에는 위에 지정한 이미지가 필요하며, 공급사 응답은 재생 데이터 또는 로컬 HTTP 서버로 검증합니다. Windows에서는 다른 빌드와 시간을 겹치지 않게 실행하면 실행 파일 잠금을 피할 수 있습니다. [검증 스크립트](scripts/verify.ps1)

v1.0.0 배포 소스를 검산할 때는 `v1.0.0` 태그의 `SOURCE_SHA256SUMS`를 사용합니다. 이 목록은 Git 관리 파일과 목록 자체를 제외한 소스 파일의 SHA-256을 담습니다. 배포 ZIP의 `VERSION.json`에는 해당 커밋과 목록의 SHA-256이 기록되어 있습니다. [v1.0.0 소스 해시 목록](https://github.com/gyomoo0424/HEXA/blob/v1.0.0/SOURCE_SHA256SUMS)
