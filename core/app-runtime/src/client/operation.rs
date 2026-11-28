use std::time::Duration;

use rentnerproxy_app_contracts::{ContractError, HttpOperation};
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;
use tokio::time::sleep;

use super::{CallOptions, PlatformClient, PlatformError};
use crate::{Problem, contracts};

/// The state of a durable operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OperationStatus {
    Accepted,
    Running,
    Cancelling,
    Cancelled,
    Succeeded,
    Failed,
}

impl OperationStatus {
    fn parse(status: &str) -> Option<Self> {
        Some(match status {
            "accepted" => Self::Accepted,
            "running" => Self::Running,
            "cancelling" => Self::Cancelling,
            "cancelled" => Self::Cancelled,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            _ => return None,
        })
    }

    /// Whether the operation succeeded, failed or was cancelled, and so changes no more.
    pub fn is_settled(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

/// Accepted work with a durable ID, validated against `Operation`. A disconnect or timeout
/// confirms neither cancellation nor rollback.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    id: String,
    status: OperationStatus,
    problem: Option<Problem>,
    document: Value,
}

impl Operation {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn status(&self) -> OperationStatus {
        self.status
    }

    /// Why a failed operation failed.
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// The whole operation document, including fields the contract adds later.
    pub fn document(&self) -> &Value {
        &self.document
    }

    pub fn into_document(self) -> Value {
        self.document
    }
}

impl TryFrom<Value> for Operation {
    type Error = ContractError;

    fn try_from(document: Value) -> Result<Self, ContractError> {
        contracts()?.validate("Operation", &document)?;
        let status = document["status"]
            .as_str()
            .and_then(OperationStatus::parse)
            .ok_or(ContractError::InvalidShape)?;
        let problem = match status {
            OperationStatus::Failed => Some(
                Problem::from_document(&document["problem"]).ok_or(ContractError::InvalidShape)?,
            ),
            _ => None,
        };
        Ok(Self {
            id: document["id"]
                .as_str()
                .ok_or(ContractError::InvalidShape)?
                .to_owned(),
            status,
            problem,
            document,
        })
    }
}

impl<'de> Deserialize<'de> for Operation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(Value::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl PlatformClient {
    /// Poll a durable operation every `interval` until it settles. Drop the future to stop
    /// waiting; that confirms neither success nor cancellation.
    ///
    /// # Errors
    ///
    /// The errors of [`PlatformClient::call`] for `getOperation`.
    pub async fn wait_for_operation(
        &self,
        operation: Operation,
        interval: Duration,
    ) -> Result<Operation, PlatformError> {
        let mut current = operation;
        while !current.status.is_settled() {
            sleep(interval).await;
            let id = current.id;
            current = self
                .call_as(
                    HttpOperation::GetOperation,
                    CallOptions::new().path_parameter(&id),
                )
                .await?;
        }
        Ok(current)
    }
}
