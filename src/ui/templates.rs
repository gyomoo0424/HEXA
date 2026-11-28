// Each template keeps arguments in the same order in both languages.
macro_rules! localized {
    ($lang:expr, Versions, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Task {}   /   Protocol {}\nEnvironment {}   /   Model {}", $($arg),+),
            Language::Korean => format!("과제 {}   /   프로토콜 {}\n환경 {}   /   모델 {}", $($arg),+),
        }
    };
    ($lang:expr, Budget, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} · {}\nModel {} / {} · key {} · environment {} ({})\nSource {} · package files verified\nSystem policy: planning {} / execution {}\nRun budgets: {}s · {} model calls · {} tool calls · {} tokens · USD {}\nModel output {} tokens · model window {} · combined request cap {} bytes\nExact context fit UNVERIFIED. System-only estimate {} tokens (UTF-8 bytes / 4). Cost is estimated; absent prices are unknown.", $($arg),+),
            Language::Korean => format!("{} · {} · {}\n모델 {} / {} · 키 {} · 실행 환경 {} ({})\n출처 {} · 패키지 파일 검증됨\n시스템 프롬프트 적용 여부  계획 {} / 실행 {}\n실행 예산  {}초 · 모델 호출 {}회 · 도구 호출 {}회 · 토큰 {}개 · USD {}\n모델 출력 {}토큰 · 문맥 창 {} · 요청 합계 한도 {}바이트\n정확한 문맥 적합성은 미검증입니다. 시스템 입력만 약 {}토큰입니다(UTF-8 바이트 ÷ 4). 비용은 추정치이며 단가가 없으면 계산할 수 없습니다.", $($arg),+),
        }
    };
    ($lang:expr, Ready, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} is ready with {}.", $($arg),+),
            Language::Korean => format!("{} 모델과 {} 환경의 사전 점검을 통과했습니다.", $($arg),+),
        }
    };
    ($lang:expr, Bytes, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{}   ·   {} bytes", $($arg),+),
            Language::Korean => format!("{}   ·   {}바이트", $($arg),+),
        }
    };
    ($lang:expr, TextSize, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} UTF-8 bytes", $($arg),+),
            Language::Korean => format!("{} · UTF-8 {}바이트", $($arg),+),
        }
    };
    ($lang:expr, UtfSize, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} UTF-8 bytes", $($arg),+),
            Language::Korean => format!("UTF-8 {}바이트", $($arg),+),
        }
    };
    ($lang:expr, Project, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} scenarios · generation-allowlist.json", $($arg),+),
            Language::Korean => format!("{} · 시나리오 {}개 · generation-allowlist.json", $($arg),+),
        }
    };
    ($lang:expr, Approved, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Approved generation inputs ({})", $($arg),+),
            Language::Korean => format!("허용된 생성용 입력({}개)", $($arg),+),
        }
    };
    ($lang:expr, Registered, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Registered and verified {} · revision {}", $($arg),+),
            Language::Korean => format!("{} 등록 및 검증 완료 · 리비전 {}", $($arg),+),
        }
    };
    ($lang:expr, TaskInfo, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} · VALID · user {} B · system {} B · {} references · {}", $($arg),+),
            Language::Korean => format!("{} · {} · 검증됨 · 사용자 {} B · 시스템 {} B · 참조 {}개 · {}", $($arg),+),
        }
    };
    ($lang:expr, Origin, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Research original (read-only) · {} / {}", $($arg),+),
            Language::Korean => format!("연구 원본(읽기 전용) · {} / {}", $($arg),+),
        }
    };
    ($lang:expr, RefSize, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} bytes", $($arg),+),
            Language::Korean => format!("{} · {}바이트", $($arg),+),
        }
    };
    ($lang:expr, Credential, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Session key: {} · {} fallback: {}", $($arg),+),
            Language::Korean => format!("세션 키 {} · 대체 환경 변수 {} 상태 {}", $($arg),+),
        }
    };
    ($lang:expr, Protocol, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Version {} · {} · workspace {}", $($arg),+),
            Language::Korean => format!("버전 {} · {} · 작업 공간 {}", $($arg),+),
        }
    };
    ($lang:expr, Policy, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Native system prompt · planning {} · execution {}", $($arg),+),
            Language::Korean => format!("시스템 프롬프트 · 계획 단계 {} · 실행 단계 {}", $($arg),+),
        }
    };
    ($lang:expr, Planning, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Planning template {} · {} retries", $($arg),+),
            Language::Korean => format!("계획 템플릿 {} · 재시도 {}회", $($arg),+),
        }
    };
    ($lang:expr, Stage, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} session · {} completion", $($arg),+),
            Language::Korean => format!("{} · 세션 {} · 종료 조건 {}", $($arg),+),
        }
    };
    ($lang:expr, Submit, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Submit at least one .{} file", $($arg),+),
            Language::Korean => format!("확장자 .{} 파일 하나 이상 제출", $($arg),+),
        }
    };
    ($lang:expr, Backend, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Backend {} · network disabled · inputs read-only", $($arg),+),
            Language::Korean => format!("실행 방식 {} · 네트워크 차단 · 입력 읽기 전용", $($arg),+),
        }
    };
    ($lang:expr, Saved, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("Saved and validated {}", $($arg),+),
            Language::Korean => format!("{} 저장 및 검증 완료", $($arg),+),
        }
    };
    ($lang:expr, Record, $($arg:expr),+ $(,)?) => {
        match $lang {
            Language::English => format!("{} · {} · {} / {} / {} / {} · {} · rep {} · {}", $($arg),+),
            Language::Korean => format!("{} · {} · {} / {} / {} / {} · {} · 반복 {} · {}", $($arg),+),
        }
    };
}
