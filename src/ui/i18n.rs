use crate::storage;
use anyhow::{Context, Result};
use eframe::egui;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    #[default]
    Korean,
    English,
}

impl Language {
    pub(crate) fn read(root: &Path) -> Result<Self> {
        let path = storage::checked(root, "settings/preferences.json")?;
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let v: Value = serde_json::from_slice(&storage::read_file(&path, 65536)?)?;
        Ok(if v["language"] == "en-US" {
            Self::English
        } else {
            Self::Korean
        })
    }
    pub(crate) fn save(self, root: &Path) -> Result<()> {
        let path = storage::checked(root, "settings/preferences.json")?;
        let mut v: Value = if path.try_exists()? {
            serde_json::from_slice(&storage::read_file(&path, 65536)?)?
        } else {
            json!({})
        };
        v.as_object_mut()
            .context("invalid preferences file")?
            .insert(
                "language".into(),
                json!(if self == Self::Korean {
                    "ko-KR"
                } else {
                    "en-US"
                }),
            );
        storage::json(&path, &v)
    }
    pub(super) fn install(self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("display-language"), self));
    }
    pub(super) fn active(ui: &egui::Ui) -> Self {
        ui.ctx()
            .data(|d| d.get_temp(egui::Id::new("display-language")))
            .unwrap_or_default()
    }
    pub(super) fn text(self, key: &str) -> &str {
        if self == Self::English {
            return key;
        }
        match key {
            "Research workspace" => "연구 작업 공간",
            "New Run" => "새 실행",
            "Tasks" => "과제",
            "Protocols" => "프로토콜",
            "Models" => "모델",
            "Environments" => "실행 환경",
            "Runs" => "실행 기록",
            "Settings" => "설정",
            "Display language" => "표시 언어",
            "Run configuration" => "실행 조건",
            "Load saved configuration" => "저장된 실행 조건 열기",
            "Configuration file" => "설정 파일",
            "Load" => "열기",
            "Task" => "과제",
            "Protocol" => "프로토콜",
            "Environment" => "실행 환경",
            "Model" => "모델",
            "Run label" => "실행 이름",
            "Repetition" => "반복 번호",
            "Suggest label and repetition" => "이름과 반복 번호 제안",
            "This repetition already exists in this experiment. Each run has a new UUID." => {
                "이 실험에는 같은 반복 번호가 있습니다. 새 실행은 별도 UUID로 기록됩니다."
            }
            "Preflight check" => "사전 점검",
            "Start run" => "실행 시작",
            "Stop run" => "실행 중지",
            "Execution monitor" => "실행 모니터",
            "Run" => "실행",
            "Stage" => "단계",
            "Stage order" => "단계 순서",
            "Recent tool" => "최근 도구",
            "Environment cleanup" => "환경 정리",
            "Turn" => "턴",
            "Model calls" => "모델 호출 수",
            "Tool calls" => "도구 호출 수",
            "Input tokens" => "입력 토큰",
            "Output tokens" => "출력 토큰",
            "Estimated USD" => "예상 비용(USD)",
            "Elapsed" => "경과 시간",
            "Event log" => "이벤트 기록",
            "Waiting for run events." => "실행 이벤트를 기다리는 중입니다.",
            "Result" => "결과",
            "Open artifacts" => "산출물 열기",
            "Open run record" => "실행 기록 열기",
            "Select…" => "선택…",
            "View full text" => "전문 보기",
            "Choose files or folder" => "파일 또는 폴더 선택",
            "Location or full file path" => "위치 또는 파일의 전체 경로",
            "Browse location" => "위치 열기",
            "Parent folder" => "상위 폴더",
            "Use selection" => "선택 적용",
            "Cancel" => "취소",
            "Choose an existing directory." => "존재하는 폴더를 선택하세요.",
            "Research project folder" => "연구 프로젝트 폴더",
            "Browse…" => "찾아보기…",
            "Open project" => "프로젝트 열기",
            "Project opened. Choose a scenario to register." => {
                "프로젝트를 열었습니다. 등록할 시나리오를 선택하세요."
            }
            "Register as Task ID" => "등록할 과제 ID",
            "Required output extension" => "필수 산출물 확장자",
            "Verify & register scenario" => "검증 후 시나리오 등록",
            "Import from research project" => "연구 프로젝트에서 가져오기",
            "Registered tasks" => "등록된 과제",
            "Registry task" => "일반 등록 과제",
            "Edit task" => "과제 수정",
            "Copy as new task" => "새 과제로 복사",
            "New task" => "새 과제",
            "Edit registered task" => "등록 과제 수정",
            "Register a task" => "과제 등록",
            "Task ID" => "과제 ID",
            "Display name" => "표시 이름",
            "Description" => "설명",
            "User prompt" => "사용자 프롬프트",
            "System prompt" => "시스템 프롬프트",
            "Choose prompt file" => "프롬프트 파일 선택",
            "System prompt (optional)" => "시스템 프롬프트(선택)",
            "Choose system file" => "시스템 파일 선택",
            "Add reference files" => "참조 파일 추가",
            "Or drop files here." => "파일을 이곳에 끌어놓을 수도 있습니다.",
            "Remove" => "제거",
            "Require submitted file" => "파일 제출 필수",
            "Output extension (optional)" => "산출물 확장자(선택)",
            "Save task" => "과제 저장",
            "Provider credentials" => "공급사 API 키",
            "API key for this session" => "이번 세션의 API 키",
            "Set / replace key" => "키 설정 또는 교체",
            "Remove session key" => "세션 키 지우기",
            "Session key set. Provider authentication untested." => {
                "세션 키를 설정했습니다. 공급사 인증은 아직 확인하지 않았습니다."
            }
            "Session key removed." => "세션 키를 지웠습니다.",
            "The selected provider uses its session key first, then the environment variable named in its model profile. Closing HEXA clears session keys." => {
                "먼저 해당 공급사의 세션 키를 확인하고, 없으면 모델 프로필에 지정한 환경 변수를 사용합니다. HEXA를 닫으면 세션 키가 지워집니다."
            }
            "Use in New Run" => "새 실행에서 사용",
            "Inputs, provenance and budget" => "입력·출처·실행 예산",
            "Refresh inputs" => "입력 새로 고침",
            "I accept possible provider charges for this run" => {
                "이번 실행에서 공급사 요금이 발생할 수 있음에 동의합니다"
            }
            "Registry" => "전체 등록부",
            "Research project" => "연구 프로젝트",
            "Experiment type" => "실험 유형",
            "Development" => "개발",
            "Pilot" => "파일럿",
            "Main" => "본실험",
            "Mock runs are recorded as Development." => "모의 실행은 개발 기록으로 저장됩니다.",
            "Submit one or more files" => "파일을 하나 이상 제출",
            "File submission optional" => "파일 제출 선택",
            "Registry ID" => "등록 ID",
            "Profile version" => "프로필 버전",
            "Provider" => "공급사",
            "API model identifier" => "공급사 모델 식별자",
            "Credential environment variable" => "API 키 환경 변수",
            "Maximum output tokens" => "최대 출력 토큰",
            "Temperature" => "온도(temperature)",
            "OpenAI reasoning effort" => "OpenAI 추론 강도",
            "Confirmed context window (tokens)" => "확인된 문맥 길이(토큰)",
            "Confirmed request limit (bytes)" => "확인된 요청 한도(바이트)",
            "Input USD / million" => "입력 100만 토큰당 USD",
            "Output USD / million" => "출력 100만 토큰당 USD",
            "Price source" => "가격 출처",
            "Price date" => "가격 기준일",
            "Mock replay file" => "모의 응답 재생 파일",
            "Pinned image and digest" => "고정 이미지와 다이제스트",
            "CPUs" => "CPU 수",
            "Memory (MiB)" => "메모리(MiB)",
            "Process limit" => "프로세스 수 한도",
            "Workspace (MiB)" => "작업 공간(MiB)",
            "Run time (seconds)" => "실행 시간(초)",
            "Tool time (seconds)" => "도구당 시간(초)",
            "Maximum stages" => "최대 단계 수",
            "Run token budget" => "실행 토큰 예산",
            "Run cost budget (USD)" => "실행 비용 예산(USD)",
            "Artifact limit (bytes)" => "산출물 한도(바이트)",
            "Request limit (bytes)" => "요청 한도(바이트)",
            "Response limit (bytes)" => "응답 한도(바이트)",
            "Tool output limit (bytes)" => "도구 출력 한도(바이트)",
            "Plan limit (bytes)" => "계획 한도(바이트)",
            "Prices are estimates. Leave unconfirmed context and price fields empty." => {
                "비용은 추정치입니다. 확인하지 않은 문맥 길이와 가격은 비워 두세요."
            }
            "Research libraries and XR compatibility are unverified. Usage is metered after each response." => {
                "연구 라이브러리와 XR 호환성은 검증되지 않았습니다. 사용량은 응답을 받을 때마다 집계합니다."
            }
            "Duplicate as new profile" => "새 프로필로 복제",
            "Save profile" => "프로필 저장",
            "Use saved profile in New Run" => "새 실행에 저장된 프로필 적용",
            "Filter records" => "기록 검색",
            "Refresh records" => "기록 새로 고침",
            "Search by UUID, task, protocol, model, environment, label, repetition, UTC Unix milliseconds or status." => {
                "UUID, 과제, 프로토콜, 모델, 환경, 이름, 반복 번호, UTC 시간(Unix 밀리초), 상태로 검색할 수 있습니다."
            }
            "COMPLETED records a structural submission. Artifact quality requires separate evaluation." => {
                "완료는 제출 형식과 파일 수집 성공을 뜻합니다. 산출물 품질은 별도로 평가합니다."
            }
            "Open Run Folder" => "실행 폴더 열기",
            "Open Artifacts Folder" => "산출물 폴더 열기",
            "Open Selected Artifact" => "선택한 산출물 열기",
            "View Execution Summary" => "실행 요약 보기",
            "Execution summary" => "실행 요약",
            "View Raw Execution Data" => "원시 실행 기록 보기",
            "Preflight not checked" => "사전 점검 전",
            "Input limit exceeded" => "입력 한도 초과",
            "Invalid package" => "유효하지 않은 패키지",
            "Checking" => "점검 중",
            "Starting" => "시작 중",
            "Preflight passed" => "사전 점검 통과",
            "Preflight failed" => "사전 점검 실패",
            "Run blocked" => "실행 차단",
            "Error" => "오류",
            "Stopping" => "중지 중",
            "Running" => "실행 중",
            "Checking previous cleanup" => "이전 실행의 정리 상태 확인 중",
            "Cleaning up" => "환경 정리 중",
            "Previous run · PENDING" => "이전 실행 정리 대기",
            "COMPLETED" => "완료",
            "ABANDONED" => "제출 없이 종료",
            "INVALID_PACKAGE" => "패키지 오류",
            "INVALID_PLAN" => "계획 오류",
            "INVALID_OUTPUT" => "출력 오류",
            "INVALID_SUBMISSION" => "제출물 오류",
            "TIMEOUT" => "시간 초과",
            "BUDGET_EXCEEDED" => "예산 초과",
            "CONTEXT_LIMIT" => "문맥 한도 초과",
            "API_ERROR" => "공급사 API 오류",
            "TOOL_ERROR" => "도구 오류",
            "ENVIRONMENT_ERROR" => "실행 환경 오류",
            "CANCELLED" => "사용자가 취소함",
            "INTERRUPTED" => "실행이 중단됨",
            "INCOMPLETE" => "불완전한 기록",
            "BLOCKED" => "차단",
            "NOT_STARTED" => "시작 전",
            "PENDING" => "대기 중",
            "UNKNOWN" => "알 수 없음",
            "TOKEN_BUDGET_EXCEEDED" => "토큰 예산을 초과했습니다.",
            "TOKEN_BUDGET_REACHED" => "토큰 예산에 도달했습니다.",
            "COST_BUDGET_EXCEEDED" => "비용 예산을 초과했습니다.",
            "COST_BUDGET_REACHED" => "비용 예산에 도달했습니다.",
            "MODEL_CALL_LIMIT" => "모델 호출 한도에 도달했습니다.",
            "TOOL_CALL_LIMIT" => "도구 호출 한도에 도달했습니다.",
            "STAGE_LIMIT" => "단계 수 한도에 도달했습니다.",
            "USAGE_UNAVAILABLE" => "공급사 사용량을 확인할 수 없습니다.",
            "COST_UNAVAILABLE" => {
                "모델 가격 또는 사용량을 확인할 수 없어 비용을 계산할 수 없습니다."
            }
            "CLEANUP_FAILED" => "환경 정리에 실패했습니다.",
            "Technical details" => "원시 상세 정보",
            "Review the details below." => "아래 상세 정보에서 원인을 확인하세요.",
            "Check the package selection, input files and field values." => {
                "패키지 선택, 입력 파일과 항목 값을 확인하세요."
            }
            "Check the Docker engine, registered image and credential settings." => {
                "Docker 엔진, 등록 이미지와 API 키 설정을 확인하세요."
            }
            "Check the project allowlist, file path and access permissions." => {
                "프로젝트 허용 목록, 파일 경로와 접근 권한을 확인하세요."
            }
            "Repetition must be a nonnegative integer." => "반복 번호는 0 이상의 정수여야 합니다.",
            "Confirm possible provider charges." => {
                "공급사 요금 발생 가능성에 동의한 뒤 실행하세요."
            }
            "Select a research project" => "연구 프로젝트를 선택하세요.",
            "Choose a registered project task" => "프로젝트에 등록한 과제를 선택하세요.",
            "set" => "설정됨",
            "empty" => "비어 있음",
            "available" => "사용 가능",
            "not set" => "미설정",
            "not required" => "필요 없음",
            "session" => "세션 키",
            "environment" => "환경 변수",
            "missing" => "없음",
            "unlimited" => "제한 없음",
            "no configured cap" => "한도 미설정",
            "unconfirmed" => "미확인",
            "registry" => "등록부",
            "true" => "사용",
            "false" => "미사용",
            "single" => "단일",
            "static" => "고정",
            "planned" => "동적 계획",
            "Fresh" => "새 세션",
            "Continue" => "세션 유지",
            "Finish" => "완료",
            "Single" => "단일",
            "Static" => "고정",
            "Planned" => "동적 계획",
            "Mock" => "모의 환경",
            "Estimated system input alone exceeds the entire run token budget. Exact token use remains unverified." => {
                "시스템 입력 추정치만으로 실행 토큰 예산을 초과합니다. 정확한 토큰 수는 확인되지 않았습니다."
            }
            "run_started" => "실행 시작",
            "model_request" => "모델 요청",
            "model_response" => "모델 응답",
            "stage_started" => "단계 시작",
            "stage_completed" => "단계 완료",
            "cleanup_started" => "정리 시작",
            "cleanup_state" => "정리 상태",
            "usage" => "사용량",
            "preflight" => "사전 점검",
            "tool_request" => "도구 요청",
            "tool_result" => "도구 결과",
            "plan_fixed" => "계획 확정",
            "previous_cleanup_pending" => "이전 환경 정리 대기",
            "previous_cleanup_blocked" => "이전 환경 정리 차단",
            "run_finished" => "실행 종료",
            "input_staged" => "입력 준비",
            "submit" => "제출",
            "FinishTool" => "완료 도구",
            "CompleteStage" => "단계 완료",
            "StaticStages" => "고정 단계",
            "PlannedStages" => "계획 단계",
            "FreshSession" => "새 세션",
            "ContinueSession" => "기존 세션",
            "PERSISTED" => "저장됨",
            "FAILED" => "실패",
            _ => key,
        }
    }
    pub(super) fn notice(self, ui: &mut egui::Ui, raw: &str, guidance: &str) {
        if raw.is_empty() {
            return;
        }
        let key = raw.split(" · ").next().unwrap_or(raw);
        let known = Language::Korean.text(key) != key;
        ui.label(self.text(if known { key } else { guidance }));
        ui.collapsing(self.text("Technical details"), |ui| {
            ui.monospace(raw);
        });
    }
}

pub(super) fn tr<'a>(ui: &egui::Ui, key: &'a str) -> &'a str {
    Language::active(ui).text(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_persists_without_changing_other_settings_or_damaged_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("한글 연구 폴더");
        std::fs::create_dir(&root).unwrap();
        assert_eq!(Language::read(&root).unwrap(), Language::Korean);
        let p = root.join("settings/preferences.json");
        storage::json(&p, &json!({"custom":"유지"})).unwrap();
        Language::English.save(&root).unwrap();
        assert_eq!(Language::read(&root).unwrap(), Language::English);
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v, json!({"language":"en-US","custom":"유지"}));
        Language::Korean.save(&root).unwrap();
        assert_eq!(Language::read(&root).unwrap(), Language::Korean);
        storage::atomic(&p, b"broken").unwrap();
        assert!(Language::English.save(&root).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"broken");
    }
}
