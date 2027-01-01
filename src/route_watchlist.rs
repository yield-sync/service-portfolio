use std::collections::BTreeMap;

use axum::extract::{ Query, State };
use axum::http::StatusCode;
use axum::routing::{ delete, get, post };
use axum::{ Json, Router };
use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use serde::{ Deserialize, Serialize };
use serde_json::{ json, Value };

use crate::auth::ServiceUser;
use crate::database::table_watchlist::{ self, WatchlistRow, MAX_ASSETS_PER_WATCHLIST, MAX_WATCHLISTS_PER_USER };
use crate::error::{ ApiError, ApiResult, JsonBody, PathParam };
use crate::route::{ find_asset_id, lookup_assets, valid_name, AssetLookups };
use crate::service_asset::AssetDetail;
use crate::service_candle::AssetPrice;
use crate::service_cryptocurrency::CryptocurrencyDetail;
use crate::service_security::SecurityDetail;
use crate::AppState;


#[derive(Deserialize)]
struct WatchlistBody
{
	name: String,
}

/**
* Exactly one of asset_id / cik / coingecko_id identifies the asset
*/
#[derive(Deserialize)]
struct AssetRef
{
	asset_id: Option<i32>,
	cik: Option<String>,
	coingecko_id: Option<String>,
}

#[derive(Serialize)]
struct WatchlistAssetDetail
{
	asset_id: i32,
	#[serde(serialize_with = "crate::util::time::ser_utc")]
	created: NaiveDateTime,

	#[serde(rename = "type")]
	asset_type: String,
	name: String,
	sector: String,
	industry: String,

	/// Latest price and percent gain per timeframe (minutes), for assets that have candles
	price: Option<Decimal>,
	changes: Option<BTreeMap<String, Option<Decimal>>>,

	/// Security only
	cik: Option<String>,
	exchange: Option<String>,

	/// Cryptocurrency only
	coingecko_id: Option<String>,

	/// Main ticker for securities, symbol for cryptocurrencies
	symbol: Option<String>,
}

#[derive(Serialize)]
struct WatchlistDetail
{
	watchlist: WatchlistRow,
	assets: Vec<WatchlistAssetDetail>,
}


pub fn router() -> Router<AppState>
{
	Router::new().route(
		"/watchlist",
		get(list).post(create)
	).route(
		"/watchlist/:id",
		get(read).put(rename).delete(remove)
	).route(
		"/watchlist/:id/asset",
		post(add_asset)
	).route(
		"/watchlist/:id/asset/:asset_id",
		delete(remove_asset)
	)
}


/// 404 (not 403) for watchlists the user does not own, so ids of other users' watchlists are not revealed
async fn owned(state: &AppState, user_id: i32, id: i32) -> ApiResult<WatchlistRow>
{
	table_watchlist::select_owned(&state.db, user_id, id).await?.ok_or_else(
		|| ApiError::not_found("Watchlist not found")
	)
}


/// GET /watchlist, or only the lists holding one asset with ?asset_id= / ?cik= / ?coingecko_id=
async fn list(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	Query(asset): Query<AssetRef>,
) -> ApiResult<Json<Vec<WatchlistRow>>>
{
	if asset.asset_id.is_none() && asset.cik.is_none() && asset.coingecko_id.is_none()
	{
		return Ok(Json(table_watchlist::select_by_user(&state.db, user_id).await?));
	}

	let asset_id: i32 = find_asset_id(
		&state,
		asset.asset_id,
		asset.cik.as_deref(),
		asset.coingecko_id.as_deref(),
	).await?;

	Ok(Json(table_watchlist::select_by_user_and_asset(&state.db, user_id, asset_id).await?))
}

/// POST /watchlist
async fn create(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	JsonBody(body): JsonBody<WatchlistBody>,
) -> ApiResult<(StatusCode, Json<WatchlistRow>)>
{
	let name: String = valid_name("Watchlist", &body.name)?;

	if table_watchlist::count_by_user(&state.db, user_id).await? >= MAX_WATCHLISTS_PER_USER
	{
		return Err(ApiError::forbidden(format!("You can only create up to {} watchlists", MAX_WATCHLISTS_PER_USER)));
	}

	let id: i32 = table_watchlist::insert(&state.db, user_id, &name).await?;

	Ok((StatusCode::CREATED, Json(owned(&state, user_id, id).await?)))
}

/// GET /watchlist/:id
async fn read(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<Json<WatchlistDetail>>
{
	let watchlist: WatchlistRow = owned(&state, user_id, id).await?;

	let rows = table_watchlist::select_assets(&state.db, id).await?;

	let asset_ids: Vec<i32> = rows.iter().map(|row| row.asset_id).collect();

	let AssetLookups { assets, securities, cryptocurrencies } = lookup_assets(&state, &asset_ids).await?;

	let prices: Vec<AssetPrice> = match &state.service_candle
	{
		Some(service_candle) => service_candle.prices(&asset_ids).await,
		None => Vec::new(),
	};

	let mut details: Vec<WatchlistAssetDetail> = Vec::with_capacity(rows.len());

	for row in rows
	{
		let asset: &AssetDetail = match assets.get(&row.asset_id)
		{
			Some(asset) => asset,
			None =>
			{
				eprintln!("service-asset has no asset {} (watchlist {}), leaving it out", row.asset_id, id);

				continue;
			}
		};

		let security: Option<&SecurityDetail> = asset.cik.as_ref().and_then(|cik| securities.get(cik));

		let cryptocurrency: Option<&CryptocurrencyDetail> = asset.coingecko_id.as_ref().and_then(
			|coingecko_id| cryptocurrencies.get(coingecko_id)
		);

		let price: Option<&AssetPrice> = prices.iter().find(|price| price.asset_id == row.asset_id);

		details.push(
			WatchlistAssetDetail
			{
				asset_id: row.asset_id,
				created: row.created,
				asset_type: asset.asset_type.clone(),
				name: asset.name.clone(),
				sector: asset.sector.clone(),
				industry: asset.industry.clone(),
				cik: asset.cik.clone(),
				price: price.map(|price| price.price),
				changes: price.map(|price| price.changes.clone()),
				exchange: security.and_then(|security| security.exchange.clone()),
				coingecko_id: asset.coingecko_id.clone(),
				symbol: security.and_then(|security| security.ticker.clone()).or_else(
					|| cryptocurrency.map(|cryptocurrency| cryptocurrency.symbol.clone())
				),
			}
		);
	}

	Ok(Json(WatchlistDetail { watchlist, assets: details }))
}

/// PUT /watchlist/:id
async fn rename(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
	JsonBody(body): JsonBody<WatchlistBody>,
) -> ApiResult<Json<WatchlistRow>>
{
	let name: String = valid_name("Watchlist", &body.name)?;

	owned(&state, user_id, id).await?;

	table_watchlist::rename(&state.db, user_id, id, &name).await?;

	Ok(Json(owned(&state, user_id, id).await?))
}

/// DELETE /watchlist/:id
async fn remove(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<StatusCode>
{
	if !table_watchlist::delete(&state.db, user_id, id).await?
	{
		return Err(ApiError::not_found("Watchlist not found"));
	}

	Ok(StatusCode::NO_CONTENT)
}

/// POST /watchlist/:id/asset
async fn add_asset(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
	JsonBody(body): JsonBody<AssetRef>,
) -> ApiResult<(StatusCode, Json<Value>)>
{
	owned(&state, user_id, id).await?;

	let asset_id: i32 = find_asset_id(&state, body.asset_id, body.cik.as_deref(), body.coingecko_id.as_deref()).await?;

	if table_watchlist::count_assets(&state.db, id).await? >= MAX_ASSETS_PER_WATCHLIST
	{
		return Err(
			ApiError::forbidden(format!("A watchlist can only hold {} assets", MAX_ASSETS_PER_WATCHLIST))
		);
	}

	table_watchlist::insert_asset(&state.db, id, asset_id).await.map_err(
		|error|
		{
			match ApiError::from(error)
			{
				ApiError::Conflict(_) => ApiError::conflict("This asset is already in the watchlist"),
				other => other,
			}
		}
	)?;

	Ok((StatusCode::CREATED, Json(json!({ "asset_id": asset_id }))))
}

/// DELETE /watchlist/:id/asset/:asset_id
async fn remove_asset(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, asset_id)): PathParam<(i32, i32)>,
) -> ApiResult<StatusCode>
{
	owned(&state, user_id, id).await?;

	if !table_watchlist::delete_asset(&state.db, id, asset_id).await?
	{
		return Err(ApiError::not_found("Asset is not in this watchlist"));
	}

	Ok(StatusCode::NO_CONTENT)
}


/**
* DB tests, set up the same way as the ones in route.rs
*/
#[cfg(test)]
pub(crate) mod tests
{
	use axum::body::Body;
	use axum::http::{ Method, Request };
	use sqlx::MySqlPool;
	use tokio::net::TcpListener;
	use tower::ServiceExt;

	use super::*;
	use crate::service_candle::ServiceCandle;
	use crate::route::tests::{ fake_lookup_services, state, test_db, SERVICE_KEY };


	const DOWN: &str = "http://127.0.0.1:1";

	async fn send(state: AppState, method: Method, uri: &str, user_id: u64, body: Value) -> (StatusCode, Value)
	{
		let request = Request::builder().method(method).uri(uri).header(
			"authorization",
			format!("Bearer {}", SERVICE_KEY),
		).header(
			"x-user-id",
			user_id.to_string(),
		).header(
			"content-type",
			"application/json",
		).body(
			Body::from(body.to_string())
		).unwrap();

		let response = crate::app(state).oneshot(request).await.unwrap();

		let status: StatusCode = response.status();

		let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();

		(status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
	}

	/**
	* A stand-in for service-asset's GET /asset/:id
	*/
	async fn fake_asset_lookup(asset_id: u64) -> String
	{
		let app: Router = Router::new().route(
			&format!("/asset/{}", asset_id),
			get(move || async move { Json(json!({ "asset_id": asset_id })) }),
		);

		let listener: TcpListener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url: String = format!("http://{}", listener.local_addr().unwrap());

		tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

		url
	}

	/**
	* Fresh users and one asset. Returns (user id, other user id, asset id).
	*/
	async fn create_test_rows(db: &MySqlPool) -> (u64, u64, u64)
	{
		sqlx::query("DELETE FROM user WHERE email LIKE 'watchlist-test%@example.com'").execute(db).await.unwrap();
		sqlx::query("DELETE FROM asset WHERE name = 'Watchlist Test Corp'").execute(db).await.unwrap();

		let user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('watchlist-test@example.com', 'x')"
		).execute(
			db
		).await.unwrap().last_insert_id();

		let other_user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('watchlist-test-other@example.com', 'x')"
		).execute(
			db
		).await.unwrap().last_insert_id();

		let asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Watchlist Test Corp', 'security', 'Technology', 'Semiconductors')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		(user_id, other_user_id, asset_id)
	}

	#[tokio::test]
	#[ignore]
	async fn watchlist_add_read_remove()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, _, asset_id) = create_test_rows(&db).await;

		let (url, _) = fake_lookup_services(
			json!([
				{
					"asset_id": asset_id,
					"type": "security",
					"name": "Watchlist Test Corp",
					"sector": "Technology",
					"industry": "Semiconductors",
					"cik": "9999961",
					"coingecko_id": null,
				},
			]),
			json!([{ "cik": "9999961", "ticker": "WTC", "exchange": "NYSE", "price": 3.5 }]),
			json!([]),
		).await;

		let app: AppState = state(&db, &url, &url, &url);

		let (status, created) = send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": " Tech " })).await;

		assert_eq!(status, StatusCode::CREATED, "{}", created);
		assert_eq!(created["name"], "Tech");

		let uri: String = format!("/watchlist/{}", created["id"]);

		let lookup_url: String = fake_asset_lookup(asset_id).await;
		let add_app: AppState = state(&db, &lookup_url, DOWN, DOWN);
		let add: String = format!("{}/asset", uri);

		let (status, body) = send(add_app.clone(), Method::POST, &add, user_id, json!({ "asset_id": asset_id })).await;

		assert_eq!(status, StatusCode::CREATED, "{}", body);

		let (status, body) = send(add_app, Method::POST, &add, user_id, json!({ "asset_id": asset_id })).await;

		assert_eq!(status, StatusCode::CONFLICT, "{}", body);

		let (status, body) = send(app.clone(), Method::GET, &uri, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::OK, "{}", body);
		assert_eq!(body["assets"][0]["symbol"], "WTC");
		// Prices come from service-candle, which is not configured here
		assert!(body["assets"][0]["price"].is_null());

		let remove: String = format!("{}/asset/{}", uri, asset_id);

		let (status, _) = send(app.clone(), Method::DELETE, &remove, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::NO_CONTENT);

		let (status, _) = send(app.clone(), Method::DELETE, &remove, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::NOT_FOUND);

		let (status, _) = send(app, Method::DELETE, &uri, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::NO_CONTENT);
	}

	#[tokio::test]
	#[ignore]
	async fn list_can_be_filtered_to_the_lists_holding_an_asset()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, other_user_id, asset_id) = create_test_rows(&db).await;

		let lookup_url: String = fake_asset_lookup(asset_id).await;
		let app: AppState = state(&db, &lookup_url, DOWN, DOWN);

		let (_, holding) = send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": "Holding" })).await;

		send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": "Empty" })).await;

		let add: String = format!("/watchlist/{}/asset", holding["id"]);

		send(app.clone(), Method::POST, &add, user_id, json!({ "asset_id": asset_id })).await;

		let uri: String = format!("/watchlist?asset_id={}", asset_id);

		let (status, body) = send(app.clone(), Method::GET, &uri, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::OK, "{}", body);
		assert_eq!(body.as_array().unwrap().len(), 1, "{}", body);
		assert_eq!(body[0]["name"], "Holding");

		let (_, body) = send(app, Method::GET, &uri, other_user_id, Value::Null).await;

		assert_eq!(body, json!([]));
	}

	/**
	* A service-candle that prices one asset. Returns its URL.
	*/
	pub(crate) async fn fake_candles(asset_id: u64) -> String
	{
		let app: Router = Router::new().route(
			"/candles/changes",
			post(
				move || async move
				{
					Json(json!([{ "asset_id": asset_id, "price": 201.5, "changes": { "1": 0.5, "1440": null } }]))
				}
			),
		);

		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();

		let url: String = format!("http://{}", listener.local_addr().unwrap());

		tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

		url
	}

	#[tokio::test]
	#[ignore]
	async fn assets_carry_the_price_and_changes_from_service_candle()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, _, asset_id) = create_test_rows(&db).await;

		let lookup_url: String = fake_asset_lookup(asset_id).await;
		let (read_url, _) = fake_lookup_services(
			json!([
				{
					"asset_id": asset_id,
					"type": "security",
					"name": "Watchlist Test Corp",
					"sector": "Technology",
					"industry": "Semiconductors",
					"cik": null,
					"coingecko_id": null,
				},
			]),
			json!([]),
			json!([]),
		).await;

		let add_app: AppState = state(&db, &lookup_url, DOWN, DOWN);
		let mut app: AppState = state(&db, &read_url, &read_url, &read_url);

		app.service_candle = Some(ServiceCandle::new(&fake_candles(asset_id).await, "unused").unwrap());

		let (_, list) = send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": "Priced" })).await;

		let uri: String = format!("/watchlist/{}", list["id"]);

		send(add_app, Method::POST, &format!("{}/asset", uri), user_id, json!({ "asset_id": asset_id })).await;

		let (status, body) = send(app.clone(), Method::GET, &uri, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::OK, "{}", body);
		assert_eq!(body["assets"][0]["price"], 201.5);
		assert_eq!(body["assets"][0]["changes"], json!({ "1": 0.5, "1440": null }));

		// The list still loads when service-candle is down
		app.service_candle = Some(ServiceCandle::new(DOWN, "unused").unwrap());

		let (status, body) = send(app, Method::GET, &uri, user_id, Value::Null).await;

		assert_eq!(status, StatusCode::OK, "{}", body);
		assert!(body["assets"][0]["price"].is_null(), "{}", body);
	}

	#[tokio::test]
	#[ignore]
	async fn another_users_watchlist_is_not_found()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, other_user_id, asset_id) = create_test_rows(&db).await;

		let app: AppState = state(&db, DOWN, DOWN, DOWN);

		let (_, created) = send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": "Mine" })).await;

		let uri: String = format!("/watchlist/{}", created["id"]);

		let attempts: [(Method, String, Value); 5] = [
			(Method::GET, uri.clone(), Value::Null),
			(Method::PUT, uri.clone(), json!({ "name": "Theirs" })),
			(Method::DELETE, uri.clone(), Value::Null),
			(Method::POST, format!("{}/asset", uri), json!({ "asset_id": asset_id })),
			(Method::DELETE, format!("{}/asset/{}", uri, asset_id), Value::Null),
		];

		for (method, path, body) in attempts
		{
			let (status, _) = send(app.clone(), method.clone(), &path, other_user_id, body).await;

			assert_eq!(status, StatusCode::NOT_FOUND, "{} {}", method, path);
		}
	}

	#[tokio::test]
	#[ignore]
	async fn watchlist_names_and_count_are_limited()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, _, _) = create_test_rows(&db).await;

		let app: AppState = state(&db, DOWN, DOWN, DOWN);

		let (status, _) = send(app.clone(), Method::POST, "/watchlist", user_id, json!({ "name": "  " })).await;

		assert_eq!(status, StatusCode::BAD_REQUEST);

		for number in 0..MAX_WATCHLISTS_PER_USER
		{
			let body: Value = json!({ "name": format!("List {}", number) });

			let (status, _) = send(app.clone(), Method::POST, "/watchlist", user_id, body).await;

			assert_eq!(status, StatusCode::CREATED);
		}

		let (status, _) = send(app, Method::POST, "/watchlist", user_id, json!({ "name": "One more" })).await;

		assert_eq!(status, StatusCode::FORBIDDEN);
	}
}
