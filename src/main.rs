// Tabs inside /** */ comments are the house style
#![allow(clippy::tabs_in_doc_comments)]

mod auth;
mod database;
mod database_schema;
mod error;
mod route;
mod route_watchlist;
mod service_asset;
mod service_candle;
mod service_cryptocurrency;
mod service_security;
mod util;

use std::env;
use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use dotenvy::dotenv;
use sqlx::MySqlPool;
use tokio::net::TcpListener;

use crate::database::database_connection::DatabaseConnection;
use crate::service_asset::ServiceAsset;
use crate::service_candle::ServiceCandle;
use crate::service_cryptocurrency::ServiceCryptocurrency;
use crate::service_security::ServiceSecurity;


/**
* Shared by every request handler. Every field is cheap to clone.
*/
#[derive(Clone)]
pub struct AppState
{
	pub db: MySqlPool,
	/// server sends this as `Authorization: Bearer <key>`
	pub service_key: Arc<str>,
	pub service_asset: ServiceAsset,
	pub service_security: ServiceSecurity,
	pub service_cryptocurrency: ServiceCryptocurrency,
	/// None when not configured: watchlists and portfolios then show no stock prices
	pub service_candle: Option<ServiceCandle>,
}

/**
* `/health` is open; every other route needs the service key (see auth.rs)
*/
fn app(state: AppState) -> Router
{
	Router::new().route("/health", get(|| async { "ok" })).merge(route::router()).merge(route_watchlist::router()).with_state(state)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>>
{
	dotenv().ok();

	let service_key: String = env::var("APP__SERVICE_KEY").map(|key| key.trim().to_string()).unwrap_or_default();

	if service_key.is_empty()
	{
		return Err("APP__SERVICE_KEY environment variable not set".into());
	}

	let service_asset_url: String = env::var("APP__SERVICE_ASSET__URL").map_err(
		|_| "APP__SERVICE_ASSET__URL environment variable not set"
	)?;

	let service_asset_key: String = env::var("APP__SERVICE_ASSET__KEY").map_err(
		|_| "APP__SERVICE_ASSET__KEY environment variable not set"
	)?;

	let service_asset: ServiceAsset = ServiceAsset::new(&service_asset_url, service_asset_key.trim())?;

	let service_security_url: String = env::var("APP__SERVICE_SECURITY__URL").map_err(
		|_| "APP__SERVICE_SECURITY__URL environment variable not set"
	)?;

	let service_security_key: String = env::var("APP__SERVICE_SECURITY__KEY").map_err(
		|_| "APP__SERVICE_SECURITY__KEY environment variable not set"
	)?;

	let service_security: ServiceSecurity = ServiceSecurity::new(&service_security_url, service_security_key.trim())?;

	let service_cryptocurrency_url: String = env::var("APP__SERVICE_CRYPTOCURRENCY__URL").map_err(
		|_| "APP__SERVICE_CRYPTOCURRENCY__URL environment variable not set"
	)?;

	let service_cryptocurrency_key: String = env::var("APP__SERVICE_CRYPTOCURRENCY__KEY").map_err(
		|_| "APP__SERVICE_CRYPTOCURRENCY__KEY environment variable not set"
	)?;

	let service_cryptocurrency: ServiceCryptocurrency = ServiceCryptocurrency::new(
		&service_cryptocurrency_url,
		service_cryptocurrency_key.trim(),
	)?;

	let service_candle: Option<ServiceCandle> = match (
		env::var("APP__SERVICE_CANDLE__URL"),
		env::var("APP__SERVICE_CANDLE__KEY"),
	)
	{
		(Ok(url), Ok(key)) => Some(ServiceCandle::new(&url, key.trim())?),
		_ =>
		{
			eprintln!("APP__SERVICE_CANDLE__URL / KEY not set: watchlists and portfolios will show no stock prices");

			None
		}
	};

	let port: String = env::var("PORT").unwrap_or_else(|_| "8080".to_string());

	let db_connection: DatabaseConnection = DatabaseConnection::new().await?;

	// [::] so Railway's private network (IPv6) can reach it; 0.0.0.0 on machines without IPv6
	let listener: TcpListener = match TcpListener::bind(format!("[::]:{}", port)).await
	{
		Ok(listener) => listener,
		Err(_) => TcpListener::bind(format!("0.0.0.0:{}", port)).await?,
	};

	println!("service-portfolio listening on port {}", port);

	let state: AppState = AppState
	{
		db: db_connection.pool().clone(),
		service_key: Arc::from(service_key),
		service_asset,
		service_security,
		service_cryptocurrency,
		service_candle,
	};

	axum::serve(listener, app(state)).await?;

	Ok(())
}

/**
* Service key checks. These need no database.
*/
#[cfg(test)]
mod tests
{
	use super::*;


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
			service_asset: ServiceAsset::new("http://127.0.0.1:1", "unused").unwrap(),
			service_security: ServiceSecurity::new("http://127.0.0.1:1", "unused").unwrap(),
			service_cryptocurrency: ServiceCryptocurrency::new("http://127.0.0.1:1", "unused").unwrap(),
			service_candle: None,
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
			service_asset: ServiceAsset::new("http://127.0.0.1:1", "unused").unwrap(),
			service_security: ServiceSecurity::new("http://127.0.0.1:1", "unused").unwrap(),
			service_cryptocurrency: ServiceCryptocurrency::new("http://127.0.0.1:1", "unused").unwrap(),
			service_candle: None,
		};

		let request = axum::http::Request::builder().uri("/health").body(axum::body::Body::empty()).unwrap();

		assert_eq!(app(state).oneshot(request).await.unwrap().status(), axum::http::StatusCode::OK);
	}
}
