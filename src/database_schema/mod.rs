mod migration;
mod view;

use sqlx::mysql::{ MySqlConnectOptions, MySqlConnection };
use sqlx::{ ConnectOptions, Connection, MySqlPool };


/// Tables other services own that this service's tables point at
const REQUIRED_TABLES: [&str; 4] = [
	"asset",
	"industry",
	"sector",
	"user",
];

/**
* Creates the database named in the URL if it doesn't exist yet. Connects through information_schema first, since the
* named database can't be connected to before it exists.
*/
pub async fn create_database(options: &MySqlConnectOptions) -> Result<(), Box<dyn std::error::Error>>
{
	let name: &str = options.get_database().ok_or("Database URL has no database name")?;

	let mut connection: MySqlConnection = options.clone().database("information_schema").connect().await?;

	sqlx::query(&format!("CREATE DATABASE IF NOT EXISTS `{}`", name.replace('`', "``"))).execute(
		&mut connection
	).await?;

	connection.close().await?;

	Ok(())
}

/**
* Creates this service's tables and triggers (migrations run once each), then recreates its views.
*/
pub async fn prepare(db: &MySqlPool) -> Result<(), Box<dyn std::error::Error>>
{
	let found: Vec<(String,)> = sqlx::query_as(
		"SELECT table_name FROM information_schema.tables WHERE table_schema = DATABASE()"
	).fetch_all(
		db
	).await?;

	let missing: Vec<&str> = REQUIRED_TABLES.iter().copied().filter(
		|required| !found.iter().any(|(table,)| table == required)
	).collect();

	if !missing.is_empty()
	{
		return Err(format!("Missing tables {:?}. Start the services that own them first.", missing).into());
	}

	sqlx::query(
		r#"
			CREATE TABLE IF NOT EXISTS service_portfolio_schema_migration (
				name VARCHAR(255) NOT NULL PRIMARY KEY,
				applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
			)
		"#
	).execute(
		db
	).await?;

	let applied: Vec<(String,)> = sqlx::query_as("SELECT name FROM service_portfolio_schema_migration").fetch_all(
		db
	).await?;

	let (industry_sector_count,): (i64,) = sqlx::query_as(
		r#"
			SELECT COUNT(*)
			FROM information_schema.columns
			WHERE table_schema = DATABASE() AND table_name = 'industry' AND column_name = 'sector'
		"#
	).fetch_one(
		db
	).await?;

	for (name, statements) in migration::MIGRATIONS
	{
		if applied.iter().any(|(applied_name,)| applied_name == name)
		{
			continue;
		}

		println!("Applying migration {}..", name);

		// There is nothing to copy once industry.sector is gone
		let skip: bool = *name == "0007_keep_industry_sectors" && industry_sector_count == 0;

		// raw_sql: MySQL can't run CREATE TRIGGER as a prepared statement
		for statement in statements.iter().filter(|_| !skip)
		{
			sqlx::raw_sql(statement).execute(db).await.map_err(|e| format!("Migration {} failed: {}", name, e))?;
		}

		sqlx::query("INSERT INTO service_portfolio_schema_migration (name) VALUES (?)").bind(name).execute(db).await?;
	}

	for statement in view::RECREATED
	{
		sqlx::raw_sql(statement).execute(db).await?;
	}

	Ok(())
}


/**
* DB tests need APP__DATABASE__URL pointing at a scratch database where the other services have already set up their
* tables. Run with: cargo test -- --ignored --test-threads=1
*/
#[cfg(test)]
mod tests
{
	use std::env;

	use dotenvy::dotenv;

	use super::*;


	async fn test_db() -> MySqlPool
	{
		dotenv().ok();

		let db: MySqlPool = MySqlPool::connect(&env::var("APP__DATABASE__URL").unwrap()).await.unwrap();

		prepare(&db).await.unwrap();

		db
	}

	/**
	* A user, a portfolio and two security assets to hang test positions on. Returns (portfolio id, asset ids).
	*/
	async fn create_test_portfolio(db: &MySqlPool) -> (u64, u64, u64)
	{
		sqlx::query("DELETE FROM user WHERE email = 'service-portfolio-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();

		let user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('service-portfolio-test@example.com', 'x')"
		).execute(
			db
		).await.unwrap().last_insert_id();

		let portfolio_id: u64 = sqlx::query("INSERT INTO portfolio (user_id, name) VALUES (?, 'Test')").bind(
			user_id
		).execute(
			db
		).await.unwrap().last_insert_id();

		let first_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Service Test Corp A', 'security', 'Technology', 'Other')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		let second_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Service Test Corp B', 'security', 'Technology', 'Other')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		(portfolio_id, first_asset_id, second_asset_id)
	}

	async fn delete_test_portfolio(db: &MySqlPool)
	{
		sqlx::query("DELETE FROM user WHERE email = 'service-portfolio-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();
	}

	#[tokio::test]
	#[ignore]
	async fn prepare_is_safe_to_run_twice()
	{
		let db: MySqlPool = test_db().await;

		prepare(&db).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			"SELECT COUNT(*) FROM service_portfolio_schema_migration WHERE name = '0001_initial_tables'"
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 1);
	}

	#[tokio::test]
	#[ignore]
	async fn prepare_drops_the_old_position_view()
	{
		let db: MySqlPool = test_db().await;

		sqlx::query("CREATE OR REPLACE VIEW v_position_detail AS SELECT 1 AS id").execute(&db).await.unwrap();

		prepare(&db).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			r#"
				SELECT COUNT(*)
				FROM information_schema.views
				WHERE table_schema = DATABASE() AND table_name = 'v_position_detail'
			"#
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 0);
	}

	#[tokio::test]
	#[ignore]
	async fn industry_targets_over_100_in_a_sector_are_rejected_by_the_database()
	{
		let db: MySqlPool = test_db().await;
		let (portfolio_id, _, _) = create_test_portfolio(&db).await;

		let upsert = |sector: &'static str, industry: &'static str, percent: u32|
		{
			sqlx::query(
				r#"
					INSERT INTO portfolio_allocation_industry (portfolio_id, sector, industry, percent_allocation)
					VALUES (?, ?, ?, ?)
					ON DUPLICATE KEY UPDATE percent_allocation = VALUES(percent_allocation)
				"#
			).bind(
				portfolio_id
			).bind(
				sector
			).bind(
				industry
			).bind(
				percent
			).execute(
				&db
			)
		};

		upsert("Technology", "Semiconductors", 60).await.unwrap();
		upsert("Technology", "Other", 40).await.unwrap();

		assert!(upsert("Technology", "Steel", 1).await.is_err(), "insert past 100% in the sector");
		assert!(upsert("Technology", "Other", 41).await.is_err(), "upsert past 100% in the sector");

		// Changing a row in a full sector, and another sector's own 100%, are fine
		upsert("Technology", "Semiconductors", 50).await.unwrap();
		upsert("Energy", "Semiconductors", 100).await.unwrap();

		let update_over: Result<_, sqlx::Error> = sqlx::query(
			r#"
				UPDATE portfolio_allocation_industry
				SET sector = 'Technology'
				WHERE portfolio_id = ? AND sector = 'Energy'
			"#
		).bind(
			portfolio_id
		).execute(
			&db
		).await;

		assert!(update_over.is_err(), "moving a target into a sector without room");

		delete_test_portfolio(&db).await;
	}

	#[tokio::test]
	#[ignore]
	async fn position_allocation_over_100_is_rejected()
	{
		let db: MySqlPool = test_db().await;
		let (portfolio_id, first_asset_id, second_asset_id) = create_test_portfolio(&db).await;

		sqlx::query("INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 80)").bind(
			first_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		let insert_over: Result<_, sqlx::Error> = sqlx::query(
			"INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 30)"
		).bind(
			second_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await;

		assert!(insert_over.is_err(), "insert taking the portfolio past 100% must be rejected");

		sqlx::query("INSERT INTO `position` (asset_id, portfolio_id, percent_allocation) VALUES (?, ?, 20)").bind(
			second_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		let update_over: Result<_, sqlx::Error> = sqlx::query(
			"UPDATE `position` SET percent_allocation = 30 WHERE portfolio_id = ? AND asset_id = ?"
		).bind(
			portfolio_id
		).bind(
			second_asset_id
		).execute(
			&db
		).await;

		assert!(update_over.is_err(), "update taking the portfolio past 100% must be rejected");

		let (count, total): (i64, rust_decimal::Decimal) = sqlx::query_as(
			"SELECT COUNT(*), SUM(percent_allocation) FROM `position` WHERE portfolio_id = ?"
		).bind(
			portfolio_id
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 2);
		assert_eq!(total, rust_decimal::Decimal::ONE_HUNDRED);

		delete_test_portfolio(&db).await;
	}

	#[tokio::test]
	#[ignore]
	async fn crypto_targets_and_overrides_move_to_defi()
	{
		let db: MySqlPool = test_db().await;
		let (portfolio_id, first_asset_id, _) = create_test_portfolio(&db).await;

		// service-asset deletes these once they've been moved off, so put them back for this test
		sqlx::query("INSERT IGNORE INTO sector (sector) VALUES ('Layer 1'), ('Layer 2'), ('Oracle')").execute(
			&db
		).await.unwrap();

		sqlx::query(
			r#"
				INSERT INTO portfolio_allocation_sector (portfolio_id, sector, percent_allocation)
				VALUES (?, 'Layer 1', 10), (?, 'Oracle', 5), (?, 'DeFi', 3), (?, 'Technology', 20)
			"#
		).bind(
			portfolio_id
		).bind(
			portfolio_id
		).bind(
			portfolio_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		sqlx::query("INSERT INTO `position` (asset_id, portfolio_id, sector_override) VALUES (?, ?, 'Layer 2')").bind(
			first_asset_id
		).bind(
			portfolio_id
		).execute(
			&db
		).await.unwrap();

		let (_, statements) = migration::MIGRATIONS.iter().find(
			|(name, _)| *name == "0003_merge_crypto_sectors_into_defi"
		).unwrap();

		for statement in statements.iter()
		{
			sqlx::raw_sql(statement).execute(&db).await.unwrap();
		}

		let targets: Vec<(String, rust_decimal::Decimal)> = sqlx::query_as(
			r#"
				SELECT sector, percent_allocation
				FROM portfolio_allocation_sector
				WHERE portfolio_id = ?
				ORDER BY sector
			"#
		).bind(
			portfolio_id
		).fetch_all(
			&db
		).await.unwrap();

		let (sector_override,): (String,) = sqlx::query_as(
			"SELECT sector_override FROM `position` WHERE portfolio_id = ?"
		).bind(
			portfolio_id
		).fetch_one(
			&db
		).await.unwrap();

		delete_test_portfolio(&db).await;

		sqlx::query("DELETE FROM sector WHERE sector IN ('Layer 1', 'Layer 2', 'Oracle')").execute(&db).await.unwrap();

		let expected: Vec<(String, rust_decimal::Decimal)> = vec![
			("DeFi".to_string(), rust_decimal::Decimal::from(18)),
			("Technology".to_string(), rust_decimal::Decimal::from(20)),
		];

		assert_eq!(targets, expected);
		assert_eq!(sector_override, "DeFi");
	}

	#[tokio::test]
	#[ignore]
	async fn create_database_creates_a_missing_database()
	{
		dotenvy::dotenv().ok();

		let name: &str = "service_portfolio_create_database_test";

		let url: String = std::env::var("APP__DATABASE__URL").unwrap();

		let options: MySqlConnectOptions = url.parse::<MySqlConnectOptions>().unwrap().database(name);

		let mut connection: MySqlConnection = options.clone().database("information_schema").connect().await.unwrap();

		sqlx::query(&format!("DROP DATABASE IF EXISTS {}", name)).execute(&mut connection).await.unwrap();

		create_database(&options).await.unwrap();

		// Running it again on a database that exists changes nothing
		create_database(&options).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			"SELECT COUNT(*) FROM information_schema.schemata WHERE schema_name = ?"
		).bind(
			name
		).fetch_one(
			&mut connection
		).await.unwrap();

		sqlx::query(&format!("DROP DATABASE {}", name)).execute(&mut connection).await.unwrap();

		assert_eq!(count, 1);
	}
}
