use chrono::NaiveDateTime;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


pub const MAX_WATCHLISTS_PER_USER: i64 = 10;
pub const MAX_ASSETS_PER_WATCHLIST: i64 = 100;


#[derive(Debug, FromRow, Serialize)]
pub struct WatchlistRow
{
	pub id: i32,
	pub user_id: i32,
	pub name: String,
	#[serde(serialize_with = "crate::util::time::ser_utc")]
	pub created: NaiveDateTime,
}

#[derive(Debug, FromRow)]
pub struct WatchlistAssetRow
{
	pub asset_id: i32,
	pub created: NaiveDateTime,
}


pub async fn select_by_user(db: &MySqlPool, user_id: i32) -> Result<Vec<WatchlistRow>, sqlx::Error>
{
	sqlx::query_as::<_, WatchlistRow>(
		"SELECT id, user_id, name, created FROM watchlist WHERE user_id = ? ORDER BY id"
	).bind(
		user_id
	).fetch_all(
		db
	).await
}

pub async fn select_by_user_and_asset(
	db: &MySqlPool,
	user_id: i32,
	asset_id: i32,
) -> Result<Vec<WatchlistRow>, sqlx::Error>
{
	sqlx::query_as::<_, WatchlistRow>(
		r#"
			SELECT watchlist.id, watchlist.user_id, watchlist.name, watchlist.created
			FROM watchlist
			JOIN watchlist_asset ON watchlist_asset.watchlist_id = watchlist.id
			WHERE watchlist.user_id = ? AND watchlist_asset.asset_id = ?
			ORDER BY watchlist.id
		"#
	).bind(
		user_id
	).bind(
		asset_id
	).fetch_all(
		db
	).await
}

/**
* @returns the watchlist only if it is owned by the user
*/
pub async fn select_owned(db: &MySqlPool, user_id: i32, id: i32) -> Result<Option<WatchlistRow>, sqlx::Error>
{
	sqlx::query_as::<_, WatchlistRow>(
		"SELECT id, user_id, name, created FROM watchlist WHERE user_id = ? AND id = ?"
	).bind(
		user_id
	).bind(
		id
	).fetch_optional(
		db
	).await
}

pub async fn count_by_user(db: &MySqlPool, user_id: i32) -> Result<i64, sqlx::Error>
{
	let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM watchlist WHERE user_id = ?").bind(user_id).fetch_one(
		db
	).await?;

	Ok(row.0)
}

pub async fn insert(db: &MySqlPool, user_id: i32, name: &str) -> Result<i32, sqlx::Error>
{
	let result = sqlx::query("INSERT INTO watchlist (user_id, name) VALUES (?, ?)").bind(user_id).bind(name).execute(
		db
	).await?;

	Ok(result.last_insert_id() as i32)
}

pub async fn rename(db: &MySqlPool, user_id: i32, id: i32, name: &str) -> Result<(), sqlx::Error>
{
	sqlx::query("UPDATE watchlist SET name = ? WHERE user_id = ? AND id = ?").bind(name).bind(user_id).bind(
		id
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete(db: &MySqlPool, user_id: i32, id: i32) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM watchlist WHERE user_id = ? AND id = ?").bind(user_id).bind(id).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}

pub async fn select_assets(db: &MySqlPool, watchlist_id: i32) -> Result<Vec<WatchlistAssetRow>, sqlx::Error>
{
	sqlx::query_as::<_, WatchlistAssetRow>(
		"SELECT asset_id, created FROM watchlist_asset WHERE watchlist_id = ? ORDER BY created, asset_id"
	).bind(
		watchlist_id
	).fetch_all(
		db
	).await
}

pub async fn count_assets(db: &MySqlPool, watchlist_id: i32) -> Result<i64, sqlx::Error>
{
	let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM watchlist_asset WHERE watchlist_id = ?").bind(
		watchlist_id
	).fetch_one(
		db
	).await?;

	Ok(row.0)
}

pub async fn insert_asset(db: &MySqlPool, watchlist_id: i32, asset_id: i32) -> Result<(), sqlx::Error>
{
	sqlx::query("INSERT INTO watchlist_asset (watchlist_id, asset_id) VALUES (?, ?)").bind(watchlist_id).bind(
		asset_id
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete_asset(db: &MySqlPool, watchlist_id: i32, asset_id: i32) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM watchlist_asset WHERE watchlist_id = ? AND asset_id = ?").bind(
		watchlist_id
	).bind(
		asset_id
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
