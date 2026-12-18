// Tabs inside /** */ comments are the house style
#![allow(clippy::tabs_in_doc_comments)]

mod auth;
mod database;
mod error;
mod route;
mod schema;
mod util;

use std::env;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use dotenvy::dotenv;
use sqlx::mysql::{ MySqlConnectOptions, MySqlPoolOptions };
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
* Shared by every request handler. Every field is cheap to clone.
*/
#[derive(Clone)]
pub struct AppState
{
	pub db: MySqlPool,
	/// server sends this as `Authorization: Bearer <key>`
	pub service_key: Arc<str>,
}


/**
* `/health` is open; every portfolio route needs the service key (see auth.rs)
*/
fn app(state: AppState) -> Router
{
	Router::new().route("/health", get(|| async { "ok" })).merge(route::router()).with_state(state)
}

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

		sqlx::query("INSERT INTO service_portfolio_schema_migration (name) VALUES (?)").bind(name).execute(db).await?;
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

	let service_key: String = env::var("APP__SERVICE_KEY").map(|key| key.trim().to_string()).unwrap_or_default();

	if service_key.is_empty()
	{
		return Err("APP__SERVICE_KEY environment variable not set".into());
	}

	let port: String = env::var("PORT").unwrap_or_else(|_| "8080".to_string());

	// Session time zone UTC: DATETIME values are read as UTC, like server
	let options: MySqlConnectOptions = MySqlConnectOptions::from_str(&database_url)?.timezone(
		Some("+00:00".to_string())
	);

	let db: MySqlPool = MySqlPoolOptions::new().max_connections(5).acquire_timeout(
		Duration::from_secs(10)
	).connect_with(
		options
	).await?;

	prepare_database(&db).await?;

	// [::] so Railway's private network (IPv6) can reach it; 0.0.0.0 on machines without IPv6
	let listener: TcpListener = match TcpListener::bind(format!("[::]:{}", port)).await
	{
		Ok(listener) => listener,
		Err(_) => TcpListener::bind(format!("0.0.0.0:{}", port)).await?,
	};

	println!("service-portfolio listening on port {}", port);

	axum::serve(listener, app(AppState { db, service_key: Arc::from(service_key) })).await?;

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

	/**
	* Sends a request to the app without touching the database: the service key check runs first
	*/
	async fn send(authorization: Option<&str>, user_id: Option<&str>) -> axum::http::StatusCode
	{
		use tower::ServiceExt;

		let state: AppState = AppState
		{
			db: MySqlPool::connect_lazy("mysql://nobody@127.0.0.1:1/none").unwrap(),
			service_key: Arc::from("test-service-key"),
		};

		let mut request = axum::http::Request::builder().uri("/portfolio");

		if let Some(authorization) = authorization
		{
			request = request.header("authorization", authorization);
		}

		if let Some(user_id) = user_id
		{
			request = request.header("x-user-id", user_id);
		}

		app(state).oneshot(request.body(axum::body::Body::empty()).unwrap()).await.unwrap().status()
	}

	#[tokio::test]
	async fn portfolio_routes_need_the_service_key()
	{
		assert_eq!(send(None, Some("1")).await, axum::http::StatusCode::UNAUTHORIZED);
		assert_eq!(send(Some("Bearer wrong-key"), Some("1")).await, axum::http::StatusCode::UNAUTHORIZED);
		assert_eq!(send(Some("Bearer test-service-ke"), Some("1")).await, axum::http::StatusCode::UNAUTHORIZED);
	}

	#[tokio::test]
	async fn portfolio_routes_need_a_user_id()
	{
		assert_eq!(send(Some("Bearer test-service-key"), None).await, axum::http::StatusCode::BAD_REQUEST);
		assert_eq!(send(Some("Bearer test-service-key"), Some("abc")).await, axum::http::StatusCode::BAD_REQUEST);
	}

	#[tokio::test]
	async fn health_is_open()
	{
		use tower::ServiceExt;

		let state: AppState = AppState
		{
			db: MySqlPool::connect_lazy("mysql://nobody@127.0.0.1:1/none").unwrap(),
			service_key: Arc::from("test-service-key"),
		};

		let request = axum::http::Request::builder().uri("/health").body(axum::body::Body::empty()).unwrap();

		assert_eq!(app(state).oneshot(request).await.unwrap().status(), axum::http::StatusCode::OK);
	}

	#[tokio::test]
	#[ignore]
	async fn prepare_database_is_safe_to_run_twice()
	{
		let db: MySqlPool = test_db().await;

		prepare_database(&db).await.unwrap();

		let (count,): (i64,) = sqlx::query_as(
			"SELECT COUNT(*) FROM service_portfolio_schema_migration WHERE name = '0001_initial_tables'"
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
