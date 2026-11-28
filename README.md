# HEXA source

이 디렉터리는 HEXA 1.0.0의 소스 저장소입니다. 실행기에 필요한 등록 패키지 예제와 회귀 시험의 원본 입력을 포함합니다. 사용자 설정과 연구 Run은 배포 폴더에서 관리합니다.

## Rebuild

Use Windows x64, the MSVC C++ build tools and Windows SDK, plus the toolchain pinned in `rust-toolchain.toml`. With the locked dependency sources available, run `cargo build --release --locked --offline`. The two release targets are `HEXA.exe` and `hexa-cli.exe`. Copy both beside the product's `VERSION.json` and registries. The runtime needs no compiler.

`scripts/verify.ps1` runs formatting, type checks, lint, ordinary tests, local Docker tests and a release build. Docker tests require a running local Linux engine and the digest recorded in `environments/docker.toml`. All provider test fixtures use replay or a loopback HTTP server. Run the suite sequentially on Windows to avoid locking an executable being relinked.

`SOURCE_SHA256SUMS` lists the exact bytes in the tagged source tree, excluding itself and Git metadata. Its own SHA-256 and the release commit are in the installed `D:\HEXA\VERSION.json`. Source and fixture filenames from historical tests are retained for reproducibility. The application UI and current user guides are in the release.
