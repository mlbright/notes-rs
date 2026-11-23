//! Reading generated records from `SELECT table.*` rows, by column name, so
//! a column order that differs from schema.json cannot misplace values.

use rusqlite::Row;
use rusqlite::types::{FromSql, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

use crate::generated::{NoteTagsRow, NotesRow, PassagesRow, SharesRow, TagsRow, Timestamp, UsersRow};

impl FromSql for Timestamp {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        String::column_result(value).map(Timestamp)
    }
}

impl ToSql for Timestamp {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

impl Timestamp {
    /// The stored text as an instant, as Active Record casts it.
    pub fn instant(&self) -> Option<rails_compat::time::Timestamp> {
        rails_compat::time::parse_db(&self.0)
    }
}

pub fn user(row: &Row<'_>) -> rusqlite::Result<UsersRow> {
    Ok(UsersRow {
        id: row.get("id")?,
        name: row.get("name")?,
        email: row.get("email")?,
        role: row.get("role")?,
        session_timeout: row.get("session_timeout")?,
        preferences: row.get("preferences")?,
        uid: row.get("uid")?,
        provider: row.get("provider")?,
        api_token: row.get("api_token")?,
        refresh_token: row.get("refresh_token")?,
        token_expires_at: row.get("token_expires_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        password_digest: row.get("password_digest")?,
    })
}

pub fn note(row: &Row<'_>) -> rusqlite::Result<NotesRow> {
    Ok(NotesRow {
        id: row.get("id")?,
        title: row.get("title")?,
        body: row.get("body")?,
        pinned: row.get("pinned")?,
        archived: row.get("archived")?,
        trashed: row.get("trashed")?,
        trashed_at: row.get("trashed_at")?,
        max_size: row.get("max_size")?,
        user_id: row.get("user_id")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        checklist: row.get("checklist")?,
        passages_version: row.get("passages_version")?,
    })
}

pub fn tag(row: &Row<'_>) -> rusqlite::Result<TagsRow> {
    Ok(TagsRow {
        id: row.get("id")?,
        name: row.get("name")?,
        color: row.get("color")?,
        user_id: row.get("user_id")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn note_tag(row: &Row<'_>) -> rusqlite::Result<NoteTagsRow> {
    Ok(NoteTagsRow {
        id: row.get("id")?,
        note_id: row.get("note_id")?,
        tag_id: row.get("tag_id")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn share(row: &Row<'_>) -> rusqlite::Result<SharesRow> {
    Ok(SharesRow {
        id: row.get("id")?,
        note_id: row.get("note_id")?,
        user_id: row.get("user_id")?,
        permission: row.get("permission")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub fn passage(row: &Row<'_>) -> rusqlite::Result<PassagesRow> {
    Ok(PassagesRow {
        id: row.get("id")?,
        note_id: row.get("note_id")?,
        position: row.get("position")?,
        title: row.get("title")?,
        heading_trail: row.get("heading_trail")?,
        body: row.get("body")?,
        digest: row.get("digest")?,
        embedding: row.get("embedding")?,
        embedding_model: row.get("embedding_model")?,
    })
}
