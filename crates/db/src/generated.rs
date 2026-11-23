//! Generated from vectors/schema.json, reference d087cb09c8750597dadc32fb77a2bae174fcfc58.
//! Storage-shaped records only: implement reference typecasting in the DB adapter.
//! No schema migration or callback behavior is generated.

/// Preserve raw database timestamp/date/decimal text until an oracle-tested codec handles it.
#[derive(Debug, Clone, PartialEq)]
pub struct Timestamp(pub String);
#[derive(Debug, Clone, PartialEq)]
pub struct Date(pub String);
#[derive(Debug, Clone, PartialEq)]
pub struct Decimal(pub String);
#[derive(Debug, Clone, PartialEq)]
pub struct Json(pub String);

/// Storage fields from `active_storage_attachments`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveStorageAttachmentsRow {
    pub id: i64,
    pub name: String,
    pub record_type: String,
    pub record_id: i64,
    pub blob_id: i64,
    pub created_at: Timestamp,
}
impl ActiveStorageAttachmentsRow {
    pub const TABLE: &'static str = "active_storage_attachments";
    pub const COLUMNS: &'static [&'static str] = &["id", "name", "record_type", "record_id", "blob_id", "created_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `active_storage_blobs`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveStorageBlobsRow {
    pub id: i64,
    pub key: String,
    pub filename: String,
    pub content_type: Option<String>,
    pub metadata: Option<String>,
    pub service_name: String,
    pub byte_size: i64,
    pub checksum: Option<String>,
    pub created_at: Timestamp,
}
impl ActiveStorageBlobsRow {
    pub const TABLE: &'static str = "active_storage_blobs";
    pub const COLUMNS: &'static [&'static str] =
        &["id", "key", "filename", "content_type", "metadata", "service_name", "byte_size", "checksum", "created_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `note_tags`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteTagsRow {
    pub id: i64,
    pub note_id: i64,
    pub tag_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
impl NoteTagsRow {
    pub const TABLE: &'static str = "note_tags";
    pub const COLUMNS: &'static [&'static str] = &["id", "note_id", "tag_id", "created_at", "updated_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `note_versions`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteVersionsRow {
    pub id: i64,
    pub note_id: i64,
    pub title: Option<String>,
    pub body: Option<String>,
    pub version_number: i64,
    pub metadata: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
impl NoteVersionsRow {
    pub const TABLE: &'static str = "note_versions";
    pub const COLUMNS: &'static [&'static str] =
        &["id", "note_id", "title", "body", "version_number", "metadata", "created_at", "updated_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `notes`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct NotesRow {
    pub id: i64,
    pub title: Option<String>,
    pub body: Option<String>,
    pub pinned: bool,
    pub archived: bool,
    pub trashed: bool,
    pub trashed_at: Option<Timestamp>,
    pub max_size: i64,
    pub user_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub checklist: bool,
    pub passages_version: Option<i64>,
}
impl NotesRow {
    pub const TABLE: &'static str = "notes";
    pub const COLUMNS: &'static [&'static str] = &[
        "id",
        "title",
        "body",
        "pinned",
        "archived",
        "trashed",
        "trashed_at",
        "max_size",
        "user_id",
        "created_at",
        "updated_at",
        "checklist",
        "passages_version",
    ];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `passages`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct PassagesRow {
    pub id: i64,
    pub note_id: i64,
    pub position: i64,
    pub title: Option<String>,
    pub heading_trail: String,
    pub body: String,
    pub digest: String,
    pub embedding: Option<Vec<u8>>,
    pub embedding_model: Option<String>,
}
impl PassagesRow {
    pub const TABLE: &'static str = "passages";
    pub const COLUMNS: &'static [&'static str] =
        &["id", "note_id", "position", "title", "heading_trail", "body", "digest", "embedding", "embedding_model"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `shares`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct SharesRow {
    pub id: i64,
    pub note_id: i64,
    pub user_id: i64,
    pub permission: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
impl SharesRow {
    pub const TABLE: &'static str = "shares";
    pub const COLUMNS: &'static [&'static str] = &["id", "note_id", "user_id", "permission", "created_at", "updated_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `tags`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct TagsRow {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    pub user_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
impl TagsRow {
    pub const TABLE: &'static str = "tags";
    pub const COLUMNS: &'static [&'static str] = &["id", "name", "color", "user_id", "created_at", "updated_at"];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}

/// Storage fields from `users`; nullability and primary keys come from the live schema.
#[derive(Debug, Clone, PartialEq)]
pub struct UsersRow {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub role: i64,
    pub session_timeout: i64,
    pub preferences: Option<String>,
    pub uid: Option<String>,
    pub provider: Option<String>,
    pub api_token: Option<String>,
    pub refresh_token: Option<String>,
    pub token_expires_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub password_digest: Option<String>,
}
impl UsersRow {
    pub const TABLE: &'static str = "users";
    pub const COLUMNS: &'static [&'static str] = &[
        "id",
        "name",
        "email",
        "role",
        "session_timeout",
        "preferences",
        "uid",
        "provider",
        "api_token",
        "refresh_token",
        "token_expires_at",
        "created_at",
        "updated_at",
        "password_digest",
    ];
    pub const PRIMARY_KEY: &'static [&'static str] = &["id"];
}
