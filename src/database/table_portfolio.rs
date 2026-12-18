use chrono::NaiveDateTime;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


pub const MAX_PORTFOLIOS_PER_USER: i64 = 5;

const SELECT_PORTFOLIO: &str = "SELECT id, user_id, name, created FROM portfolio";


#[derive(Debug, FromRow, Serialize)]
pub struct PortfolioRow
{
	pub id: i32,
	pub user_id: i32,
	pub name: String,
	#[serde(serialize_with = "crate::util::time::ser_utc")]
	pub created: NaiveDateTime,
}


pub async fn select_by_user(db: &MySqlPool, user_id: i32) -> Result<Vec<PortfolioRow>, sqlx::Error>
{
	sqlx::query_as::<_, PortfolioRow>(&format!("{} WHERE user_id = ? ORDER BY id", SELECT_PORTFOLIO)).bind(
		user_id
	).fetch_all(
		db
	).await
}

/**
* @returns the portfolio only if it is owned by the user
*/
pub async fn select_owned(db: &MySqlPool, user_id: i32, id: i32) -> Result<Option<PortfolioRow>, sqlx::Error>
{
	sqlx::query_as::<_, PortfolioRow>(&format!("{} WHERE user_id = ? AND id = ?", SELECT_PORTFOLIO)).bind(
		user_id
	).bind(
		id
	).fetch_optional(
		db
	).await
}

pub async fn count_by_user(db: &MySqlPool, user_id: i32) -> Result<i64, sqlx::Error>
{
	let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM portfolio WHERE user_id = ?").bind(user_id).fetch_one(
		db
	).await?;

	Ok(row.0)
}

pub async fn insert(db: &MySqlPool, user_id: i32, name: &str) -> Result<i32, sqlx::Error>
{
	let result = sqlx::query("INSERT INTO portfolio (user_id, name) VALUES (?, ?)").bind(user_id).bind(name).execute(
		db
	).await?;

	Ok(result.last_insert_id() as i32)
}

pub async fn rename(db: &MySqlPool, user_id: i32, id: i32, name: &str) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("UPDATE portfolio SET name = ? WHERE user_id = ? AND id = ?").bind(name).bind(
		user_id
	).bind(
		id
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}

pub async fn delete(db: &MySqlPool, user_id: i32, id: i32) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM portfolio WHERE user_id = ? AND id = ?").bind(user_id).bind(id).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
