#[derive(Debug, Clone)]
pub struct GraphqlTransport {
    pub endpoint: String,
}

impl GraphqlTransport {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }
}
