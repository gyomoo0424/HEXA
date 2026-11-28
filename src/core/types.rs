use crate::package::{Limits, Model};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Status {
    Completed,
    Abandoned,
    InvalidPackage,
    InvalidPlan,
    InvalidOutput,
    InvalidSubmission,
    Timeout,
    BudgetExceeded,
    ContextLimit,
    ApiError,
    ToolError,
    EnvironmentError,
    Cancelled,
    Interrupted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReasonCode {
    TokenBudgetExceeded,
    TokenBudgetReached,
    CostBudgetExceeded,
    CostBudgetReached,
    ModelCallLimit,
    ToolCallLimit,
    StageLimit,
    UsageUnavailable,
    CostUnavailable,
    Cancelled,
    EnvironmentError,
    CleanupFailed,
    Timeout,
}
#[derive(Debug, thiserror::Error)]
#[error("{status:?}: {reason}")]
pub struct Fault {
    pub status: Status,
    pub reason: String,
    pub reason_code: Option<ReasonCode>,
}
impl Fault {
    pub fn new(status: Status, reason: impl std::fmt::Display) -> Self {
        Self {
            status,
            reason: reason.to_string(),
            reason_code: match status {
                Status::Cancelled => Some(ReasonCode::Cancelled),
                Status::EnvironmentError => Some(ReasonCode::EnvironmentError),
                Status::Timeout => Some(ReasonCode::Timeout),
                _ => None,
            },
        }
    }
}
impl Fault {
    pub fn budget(code: ReasonCode) -> Self {
        let name = serde_json::to_value(code).expect("reason code is a unit variant");
        Self {
            status: Status::BudgetExceeded,
            reason: name.as_str().unwrap().to_owned(),
            reason_code: Some(code),
        }
    }
}
pub type Outcome<T> = std::result::Result<T, Fault>;
pub trait Classify<T> {
    fn at(self, status: Status) -> Outcome<T>;
}
impl<T, E: std::fmt::Display> Classify<T> for Result<T, E> {
    fn at(self, status: Status) -> Outcome<T> {
        self.map_err(|e| Fault::new(status, e))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunResult {
    pub run_id: String,
    pub status: Status,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<ReasonCode>,
    pub elapsed_ms: u64,
    pub directory: PathBuf,
    pub artifacts: Vec<Value>,
}
pub type Observer = Arc<dyn Fn(Value) + Send + Sync>;
#[derive(Default)]
pub struct Meter {
    pub calls: u64,
    pub tools: u64,
    pub stages: usize,
    input: u64,
    output: u64,
    in_reports: u64,
    out_reports: u64,
}
impl Meter {
    pub fn record(&mut self, i: Option<u64>, o: Option<u64>) {
        if let Some(v) = i {
            self.input = self.input.saturating_add(v);
            self.in_reports += 1;
        }
        if let Some(v) = o {
            self.output = self.output.saturating_add(v);
            self.out_reports += 1;
        }
    }
    fn tokens(&self) -> (Option<u64>, Option<u64>) {
        (
            (self.in_reports == self.calls).then_some(self.input),
            (self.out_reports == self.calls).then_some(self.output),
        )
    }
    fn cost(&self, m: &Model) -> Option<f64> {
        let (i, o) = self.tokens();
        let p = m.pricing.as_ref()?;
        let cost =
            (i? as f64 * p.input_usd_per_million + o? as f64 * p.output_usd_per_million) / 1e6;
        cost.is_finite().then_some(cost)
    }
    pub fn snapshot(&self, m: &Model) -> Value {
        let (i, o) = self.tokens();
        json!({"usage_basis":"reported_response_counts","pre_request_token_estimate":Value::Null,"pre_request_cost_estimate_usd":Value::Null,"usage_complete":i.is_some() && o.is_some(),"model_calls":self.calls,"tool_calls":self.tools,"stages_started":self.stages,"input_tokens":i,"output_tokens":o,"calls_with_input_usage":self.in_reports,"calls_with_output_usage":self.out_reports,"cost_usd":self.cost(m),"cost_basis":if m.pricing.is_some(){"configured_flat_rates"}else{"unavailable"},"cost_kind":if self.cost(m).is_some() {"estimated"} else {"unknown"},"currency":"USD","price_model":m.model_id,"cache_or_service_tier_pricing_applied":false,"pricing":m.pricing,"technical_retries":0})
    }
    pub fn check(&self, l: &Limits, m: &Model, before: bool) -> Outcome<()> {
        let (i, o) = self.tokens();
        if let Some(limit) = l.tokens {
            let sum = i
                .zip(o)
                .map(|(a, b)| a.saturating_add(b))
                .ok_or_else(|| Fault::budget(ReasonCode::UsageUnavailable))?;
            if sum > limit {
                return Err(Fault::budget(ReasonCode::TokenBudgetExceeded));
            }
            if before && sum == limit {
                return Err(Fault::budget(ReasonCode::TokenBudgetReached));
            }
        }
        if let Some(limit) = l.cost_usd {
            if m.pricing.is_some() && (i.is_none() || o.is_none()) {
                return Err(Fault::budget(ReasonCode::UsageUnavailable));
            }
            let cost = self
                .cost(m)
                .ok_or_else(|| Fault::budget(ReasonCode::CostUnavailable))?;
            if cost > limit {
                return Err(Fault::budget(ReasonCode::CostBudgetExceeded));
            }
            if before && cost >= limit {
                return Err(Fault::budget(ReasonCode::CostBudgetReached));
            }
        }
        Ok(())
    }
}
