//! SessionsController (sign-in and sign-out), and `has_secure_password`'s
//! check as the bcrypt gem performs it.

use db::generated::UsersRow;
use db::rows;
use db::rusqlite::OptionalExtension;
use db::rusqlite::types::Value as Sql;

use crate::html::{Action, Controller, Halt, finish};
use crate::params::Param;
use crate::session;
use crate::state::State;
use crate::web::{Context, Failure, Response};

/// `BCrypt::Password.new(digest).is_password?(secret)`: the secret's first 72
/// bytes, as a C string (Rails raises on a NUL byte inside them).
pub fn bcrypt_matches(digest: &str, secret: &[u8]) -> Result<bool, Failure> {
    let secret = &secret[..secret.len().min(72)];
    if secret.contains(&0) {
        return Err(Failure::Internal);
    }
    Ok(bcrypt::verify(secret, digest).unwrap_or(false))
}

/// `User.find_by(email:)` for a parameter: `=` for a string, `IS NULL` for
/// none, `IN` for a list of strings.
fn find_by_email(state: &State, email: Option<&Param>) -> Result<Option<UsersRow>, Failure> {
    let (condition, binds): (String, Vec<Sql>) = match email {
        None | Some(Param::Nil) => (r#""users"."email" IS NULL"#.into(), vec![]),
        Some(Param::Str(s)) => (r#""users"."email" = ?"#.into(), vec![Sql::Text(s.clone())]),
        Some(Param::Arr(items)) if items.iter().all(|i| matches!(i, Param::Str(_))) => {
            let values: Vec<Sql> = items.iter().filter_map(|i| i.as_str()).map(|s| Sql::Text(s.into())).collect();
            if values.is_empty() {
                return Ok(None);
            }
            (db::in_list(r#""users"."email""#, values.len()), values)
        }
        Some(_) => return Err(Failure::Internal),
    };
    let sql = format!(r#"SELECT "users".* FROM "users" WHERE {condition} LIMIT ?"#);
    let mut binds = binds;
    binds.push(Sql::Integer(1));
    Ok(state.db.read(|c| c.prepare(&sql)?.query_row(db::rusqlite::params_from_iter(binds), rows::user).optional())?)
}

/// `User.authenticate_by_password(email, password)`.
pub(crate) fn authenticate_by_password(
    state: &State,
    email: Option<&Param>,
    password: Option<&Param>,
) -> Result<Option<UsersRow>, Failure> {
    let Some(user) = find_by_email(state, email)? else { return Ok(None) };
    let Some(digest) = user.password_digest.clone().filter(|d| !rails_compat::ruby::is_blank(d)) else { return Ok(None) };
    let secret = password.map(Param::to_ruby_s).unwrap_or_default();
    Ok(if bcrypt_matches(&digest, secret.as_bytes())? { Some(user) } else { None })
}

/// SessionsController (skips check_session_timeout for all three actions).
pub fn sessions(state: &State, ctx: &Context<'_>, action: &str) -> Result<Response, Failure> {
    let mut c = Controller::new(state, ctx);
    finish((|| -> Action {
        c.before_actions(false)?;
        match action {
            "new" => {
                if c.logged_in()? {
                    return c.redirect_to("/notes", None);
                }
                c.render(false, |view| crate::views::sessions_new(view, 200))
            }
            "create_from_password" => {
                let params = ctx.params().map_err(Failure::from)?;
                match authenticate_by_password(state, params.get("email"), params.get("password"))? {
                    Some(user) => {
                        {
                            let mut session = ctx.session.borrow_mut();
                            session.set("user_id", serde_json::Value::from(user.id))?;
                            session.set("last_seen_at", session::time_value(rails_compat::time::Timestamp::now()))?;
                        }
                        c.redirect_to("/notes", Some(("notice", "Signed in successfully.")))
                    }
                    None => {
                        ctx.session.borrow_mut().flash()?.now("alert", "Invalid email or password.");
                        c.render(true, |view| crate::views::sessions_new(view, 422))
                    }
                }
            }
            "destroy" => {
                ctx.session.borrow_mut().reset()?;
                c.redirect_to("/login", Some(("notice", "Signed out.")))
            }
            _ => Err(Halt::Failure(Failure::NotImplemented)),
        }
    })())
}
