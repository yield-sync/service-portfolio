mod schema;

use std::env;
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use dotenvy::dotenv;
use sqlx::mysql::MySqlPoolOptions;
use sqlx::MySqlPool;
use tokio::net::TcpListener;


/// Tables other services own that this service's tables and views point at
const REQUIRED_TABLES: [&str; 6] = [
	"asset",
	"cryptocurrency",
	"sector",
	"security",
	"security_exchange_ticker",
	"user",
];

/**
* Creates this service's tables and triggers (migrations run once each), then recreates its views.
*/
async fn prepare_database(db: &MySqlPool) -> Result<(), Box<dyn std::error::Error>>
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
			CREATE TABLE IF NOT EXISTS portfolio_service_schema_migration (
				name VARCHAR(255) NOT NULL PRIMARY KEY,
				applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
			)
		"#
	).execute(
		db
	).await?;

	let applied: Vec<(String,)> = sqlx::query_as("SELECT name FROM portfolio_service_schema_migration").fetch_all(
		db
	).await?;

	for (name, statements) in schema::MIGRATIONS
	{
		if applied.iter().any(|(applied_name,)| applied_name == name)
		{
			continue;
		}

		println!("Applying migration {}..", name);

		// raw_sql: MySQL can't run CREATE TRIGGER as a prepared statement
		for statement in statements.iter()
		{
			sqlx::raw_sql(statement).execute(db).await.map_err(|e| format!("Migration {} failed: {}", name, e))?;
		}

		sqlx::query("INSERT INTO portfolio_service_schema_migration (name) VALUES (?)").bind(name).execute(db).await?;
	}

	for statement in schema::RECREATED
	{
		sqlx::raw_sql(statement).execute(db).await?;
	}

	Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>>
{
	dotenv().ok();

	let database_url: String = env::var("APP__DATABASE__URL").map_err(
		|_| "APP__DATABASE__URL environment variable not set"
	)?;

	let port: String = env::var("PORT").unwrap_or_else(|_| "8080".to_string());

	let db: MySqlPool = MySqlPoolOptions::new().max_connections(5).acquire_timeout(Duration::from_secs(10)).connect(
		&database_url
	).await?;

	prepare_database(&db).await?;

	// [::] so Railway's private network (IPv6) can reach it; 0.0.0.0 on machines without IPv6
	let listener: TcpListener = match TcpListener::bind(format!("[::]:{}", port)).await
	{
		Ok(listener) => listener,
		Err(_) => TcpListener::bind(format!("0.0.0.0:{}", port)).await?,
	};

	println!("portfolio-service listening on port {}", port);

	axum::serve(listener, Router::new().route("/health", get(|| async { "ok" }))).await?;

	Ok(())
}

/**
* DB tests need APP__DATABASE__URL pointing at a scratch database where the other services have already set up their
* tables. Run with: cargo test -- --ignored --test-threads=1
*/
#[cfg(test)]
mod tests
{
	use super::*;


	async fn test_db() -> MySqlPool
	{
		dotenv().ok();

		let db: MySqlPool = MySqlPool::connect(&env::var("APP__DATABASE__URL").unwrap()).await.unwrap();

		prepare_database(&db).await.unwrap();

		db
	}

	/**
	* A user, a portfolio and two security assets to hang test positions on. Returns (portfolio id, asset ids).
	*/
	async fn create_test_portfolio(db: &MySqlPool) -> (u64, u64, u64)
	{
		sqlx::query("DELETE FROM user WHERE email = 'portfolio-service-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();

		let user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('portfolio-service-test@example.com', 'x')"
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
		sqlx::query("DELETE FROM user WHERE email = 'portfolio-service-test@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Service Test Corp%'").execute(db).await.unwrap();
	}

	#[tokio::test]
	#[ignore]
	async fn prepare_database_is_safe_to_run_twice()
	{
		let db: MySqlPool = test_db().await;

		prepare_database(&db).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			"SELECT COUNT(*) FROM portfolio_service_schema_migration WHERE name = '0001_initial_tables'"
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 1);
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

		let (count, name): (i64, String) = sqlx::query_as(
			"SELECT COUNT(*), MIN(name) FROM v_position_detail WHERE portfolio_id = ?"
		).bind(
			portfolio_id
		).fetch_one(
			&db
		).await.unwrap();

		assert_eq!(count, 2);
		assert_eq!(name, "Portfolio Service Test Corp A");

		delete_test_portfolio(&db).await;
	}
}
