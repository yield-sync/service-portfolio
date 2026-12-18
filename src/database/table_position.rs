use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use serde::Serialize;
use sqlx::{ FromRow, MySqlPool };


pub const MAX_POSITIONS_PER_PORTFOLIO: i64 = 150;


/**
* A position joined with its asset, and with the security or cryptocurrency it is
*/
#[derive(Debug, FromRow, Serialize)]
pub struct PositionDetail
{
	pub id: i32,
	pub asset_id: i32,
	pub balance: Decimal,
	pub percent_allocation: Decimal,
	pub sector_override: Option<String>,
	#[serde(serialize_with = "crate::util::time::ser_utc_option")]
	pub created: Option<NaiveDateTime>,

	#[serde(rename = "type")]
	pub asset_type: String,
	pub name: String,
	pub sector: String,
	pub industry: String,
	/// sector_override if set, otherwise the asset's sector
	pub effective_sector: String,

	/// Security only
	pub cik: Option<String>,
	pub price: Option<Decimal>,
	pub exchange: Option<String>,

	/// Cryptocurrency only
	pub coingecko_id: Option<String>,

	/// Primary ticker for securities (first alphabetically), symbol for cryptocurrencies
	pub symbol: Option<String>,
}

/**
* @dev Reads this service's v_position_detail view, which works on MySQL and MariaDB
*/
pub async fn select_detail_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<Vec<PositionDetail>, sqlx::Error>
{
	sqlx::query_as::<_, PositionDetail>(
		r#"
			SELECT
				id,
				asset_id,
				balance,
				percent_allocation,
				sector_override,
				created,
				asset_type,
				name,
				sector,
				industry,
				effective_sector,
				cik,
				price,
				exchange,
				coingecko_id,
				symbol
			FROM v_position_detail
			WHERE portfolio_id = ?
			ORDER BY percent_allocation DESC, id
		"#
	).bind(
		portfolio_id
	).fetch_all(
		db
	).await
}

pub async fn count_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<i64, sqlx::Error>
{
	let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM `position` WHERE portfolio_id = ?").bind(
		portfolio_id
	).fetch_one(
		db
	).await?;

	Ok(row.0)
}

pub async fn exists_in_portfolio(db: &MySqlPool, portfolio_id: i32, id: i32) -> Result<bool, sqlx::Error>
{
	let row: Option<(i32,)> = sqlx::query_as("SELECT id FROM `position` WHERE portfolio_id = ? AND id = ?").bind(
		portfolio_id
	).bind(
		id
	).fetch_optional(
		db
	).await?;

	Ok(row.is_some())
}

/**
* @dev The before_insert_position trigger rejects the insert if the portfolio would exceed 100%
*/
pub async fn insert(
	db: &MySqlPool,
	portfolio_id: i32,
	asset_id: i32,
	percent_allocation: Decimal,
	balance: Decimal,
	sector_override: Option<&str>,
) -> Result<i32, sqlx::Error>
{
	let result = sqlx::query(
		r#"
			INSERT INTO `position` (portfolio_id, asset_id, percent_allocation, balance, sector_override)
			VALUES (?, ?, ?, ?, ?)
		"#
	).bind(
		portfolio_id
	).bind(
		asset_id
	).bind(
		percent_allocation
	).bind(
		balance
	).bind(
		sector_override
	).execute(
		db
	).await?;

	Ok(result.last_insert_id() as i32)
}

/**
* Partial update. `sector_override`: None = keep, Some(None) = clear, Some(Some(x)) = set.
*/
pub async fn update(
	db: &MySqlPool,
	portfolio_id: i32,
	id: i32,
	percent_allocation: Option<Decimal>,
	balance: Option<Decimal>,
	sector_override: Option<Option<&str>>,
) -> Result<(), sqlx::Error>
{
	sqlx::query(
		r#"
			UPDATE `position`
			SET
				percent_allocation = COALESCE(?, percent_allocation),
				balance = COALESCE(?, balance),
				sector_override = IF(?, ?, sector_override)
			WHERE portfolio_id = ? AND id = ?
		"#
	).bind(
		percent_allocation
	).bind(
		balance
	).bind(
		sector_override.is_some()
	).bind(
		sector_override.flatten()
	).bind(
		portfolio_id
	).bind(
		id
	).execute(
		db
	).await?;

	Ok(())
}

pub async fn delete(db: &MySqlPool, portfolio_id: i32, id: i32) -> Result<bool, sqlx::Error>
{
	let result = sqlx::query("DELETE FROM `position` WHERE portfolio_id = ? AND id = ?").bind(portfolio_id).bind(
		id
	).execute(
		db
	).await?;

	Ok(result.rows_affected() > 0)
}
