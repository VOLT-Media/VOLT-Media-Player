use volt_model::common::time::TimestampMs;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKey {
    pub id: i64,
    pub app_name: String,
    pub access_token: String,
    pub created_at: TimestampMs,
    pub last_activity_at: TimestampMs,
}
