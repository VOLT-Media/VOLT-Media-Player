#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushProvider {
    WebPush,
    Apns,
    Fcm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushEndpoint {
    pub provider: PushProvider,
    pub token: String,
}
