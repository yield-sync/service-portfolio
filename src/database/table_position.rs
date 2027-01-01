use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use sqlx::{ FromRow, MySqlPool };


pub const MAX_POSITIONS_PER_PORTFOLIO: i64 = 150;


/**
* A position as this service stores it. Its asset's name, sector, ticker and so on come from the other services.
*/
#[derive(Debug, FromRow)]
pub struct PositionRow
{
	pub id: i32,
	pub asset_id: i32,
	pub balance: Decimal,
	pub percent_allocation: Decimal,
	pub sector_override: Option<String>,
	pub industry_override: Option<String>,
	pub created: Option<NaiveDateTime>,
}

pub async fn select_by_portfolio(db: &MySqlPool, portfolio_id: i32) -> Result<Vec<PositionRow>, sqlx::Error>
{
	sqlx::query_as::<_, PositionRow>(
		r#"
			SELECT
				id,
				asset_id,
				balance,
				percent_allocation,
				sector_override,
				industry_override,
				created
			FROM `position`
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
* Partial update. `sector_override` and `industry_override`: None = keep, Some(None) = clear, Some(Some(x)) = set.
*/
pub async fn update(
	db: &MySqlPool,
	portfolio_id: i32,
	id: i32,
	percent_allocation: Option<Decimal>,
	balance: Option<Decimal>,
	sector_override: Option<Option<&str>>,
	industry_override: Option<Option<&str>>,
) -> Result<(), sqlx::Error>
{
	sqlx::query(
		r#"
			UPDATE `position`
			SET
				percent_allocation = COALESCE(?, percent_allocation),
				balance = COALESCE(?, balance),
				sector_override = IF(?, ?, sector_override),
				industry_override = IF(?, ?, industry_override)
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
		industry_override.is_some()
	).bind(
		industry_override.flatten()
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
