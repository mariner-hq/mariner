use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct DownloadReadinessResponse {
    /// Bearer for the corresponding readiness GET only. Never put it in a URL.
    pub token: String,
    /// Unix seconds. Session revocation, restart or explicit revocation can end it earlier.
    pub expires_at: i64,
}

#[derive(Serialize, ToSchema)]
pub struct DownloadTicketResponse {
    /// Bearer for the corresponding transfer GET only. Never put it in a URL.
    pub token: String,
    /// Unix seconds. Session revocation, restart or explicit revocation can end it earlier.
    pub expires_at: i64,
    /// Quoted lowercase SHA-256 of the entire attachment. Send verbatim in If-Match.
    pub etag: String,
    pub file_size: i64,
}

/// Schema-only marker: the response is a binary stream, never a JSON array.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct AttachmentBytes(pub Vec<u8>);

impl DownloadTicketResponse {
    pub fn from_ticket(
        ticket: mariner_core::services::download::transfer::Ticket,
    ) -> Result<Self, DownloadReadinessResponse> {
        match ticket.etag {
            Some(etag) => Ok(Self {
                token: ticket.token,
                expires_at: ticket.expires_at,
                etag,
                file_size: ticket.file_size,
            }),
            None => Err(DownloadReadinessResponse {
                token: ticket.token,
                expires_at: ticket.expires_at,
            }),
        }
    }
}
