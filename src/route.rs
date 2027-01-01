use std::collections::{ BTreeMap, HashMap };

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{ get, post, put };
use axum::{ Json, Router };
use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use serde::{ Deserialize, Deserializer, Serialize };
use serde_json::{ json, Value };

use crate::auth::ServiceUser;
use crate::database::table_portfolio::{ self, PortfolioRow, MAX_PORTFOLIOS_PER_USER };
use crate::database::table_position::{ self, PositionRow, MAX_POSITIONS_PER_PORTFOLIO };
use crate::database::table_industry;
use crate::database::table_industry_allocation::{ self, IndustryAllocationRow };
use crate::database::table_sector;
use crate::database::table_sector_allocation::{ self, SectorAllocationRow };
use crate::error::{ ApiError, ApiResult, JsonBody, PathParam };
use crate::service_asset::AssetDetail;
use crate::service_candle::AssetPrice;
use crate::service_cryptocurrency::CryptocurrencyDetail;
use crate::service_security::SecurityDetail;
use crate::util::cik::normalize_cik;
use crate::util::sanitize_coingecko_id;
use crate::AppState;


#[derive(Deserialize)]
struct PortfolioBody
{
	name: String,
}

/**
* Exactly one of asset_id / cik / coingecko_id identifies the asset
*/
#[derive(Deserialize)]
struct PositionCreate
{
	asset_id: Option<i32>,
	cik: Option<String>,
	coingecko_id: Option<String>,
	percent_allocation: Decimal,
	balance: Decimal,
	sector_override: Option<String>,
}

#[derive(Deserialize)]
struct PositionUpdate
{
	percent_allocation: Option<Decimal>,
	balance: Option<Decimal>,
	/// Absent = keep, null = clear, string = set
	#[serde(default, deserialize_with = "double_option")]
	sector_override: Option<Option<String>>,
	/// Same. The industry also decides the sector, so a position has this or `sector_override`, never both
	#[serde(default, deserialize_with = "double_option")]
	industry_override: Option<Option<String>>,
}

#[derive(Deserialize)]
struct SectorAllocationBody
{
	percent_allocation: Decimal,
}

#[derive(Deserialize)]
struct IndustryAllocationBody
{
	percent_allocation: Decimal,
}

#[derive(Serialize)]
struct SectorSummary
{
	sector: String,
	/// Share of the portfolio's value held in this sector (overrides win over the asset's sector)
	actual_percent: Decimal,
	/// Target from the portfolio's sector allocations; null if none is set
	target_percent: Option<Decimal>,
}

impl SectorSummary
{
	fn empty(sector: &str) -> Self
	{
		SectorSummary { sector: sector.to_string(), actual_percent: Decimal::ZERO, target_percent: None }
	}
}

#[derive(Serialize)]
struct IndustrySummary
{
	industry: String,
	/// The sector this industry belongs to
	sector: String,
	/// This industry's share of its sector's value, 0 to 100
	actual_percent: Decimal,
	/// Share of the sector to aim for. Optional; null if none is set
	target_percent: Option<Decimal>,
}

impl IndustrySummary
{
	fn empty(industry: &str, sector: &str) -> Self
	{
		IndustrySummary
		{
			industry: industry.to_string(),
			sector: sector.to_string(),
			actual_percent: Decimal::ZERO,
			target_percent: None,
		}
	}
}

/**
* A position with its asset (from service-asset) and its security (service-security) or cryptocurrency
* (service-cryptocurrency)
*/
#[derive(Serialize)]
struct PositionDetail
{
	id: i32,
	asset_id: i32,
	balance: Decimal,
	percent_allocation: Decimal,
	/// This holding's share of the portfolio's value; null without a price
	actual_percent: Option<Decimal>,
	sector_override: Option<String>,
	industry_override: Option<String>,
	#[serde(serialize_with = "crate::util::time::ser_utc_option")]
	created: Option<NaiveDateTime>,

	#[serde(rename = "type")]
	asset_type: String,
	name: String,
	sector: String,
	industry: String,
	/// The industry override's sector, else sector_override, else the asset's sector
	effective_sector: String,
	/// industry_override if set, otherwise the asset's industry
	effective_industry: String,

	/// Security only
	cik: Option<String>,
	price: Option<Decimal>,
	exchange: Option<String>,

	/// Cryptocurrency only
	coingecko_id: Option<String>,

	/// Main ticker for securities, symbol for cryptocurrencies
	symbol: Option<String>,
}

#[derive(Serialize)]
struct PortfolioDetail
{
	portfolio: PortfolioRow,
	positions: Vec<PositionDetail>,
	total_percent_allocation: Decimal,
	sectors: Vec<SectorSummary>,
	industries: Vec<IndustrySummary>,
}


/// What the other services know about a set of assets
struct AssetLookups
{
	pub assets: HashMap<i32, AssetDetail>,
	/// By CIK
	pub securities: HashMap<String, SecurityDetail>,
	/// By CoinGecko id
	pub cryptocurrencies: HashMap<String, CryptocurrencyDetail>,
}


fn double_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
	D: Deserializer<'de>,
{
	Option::<String>::deserialize(deserializer).map(Some)
}


pub fn router() -> Router<AppState>
{
	Router::new().route(
		"/portfolio",
		get(list).post(create)
	).route(
		"/portfolio/:id",
		get(read).put(rename).delete(remove)
	).route(
		"/portfolio/:id/position",
		post(create_position)
	).route(
		"/portfolio/:id/position/:position_id",
		put(update_position).delete(delete_position)
	).route(
		"/portfolio/:id/sector-allocation",
		get(list_sector_allocations)
	).route(
		"/portfolio/:id/sector-allocation/:sector",
		put(set_sector_allocation).delete(delete_sector_allocation)
	).route(
		"/portfolio/:id/industry-allocation/:industry",
		put(set_industry_allocation).delete(delete_industry_allocation)
	)
}


fn valid_name(kind: &str, name: &str) -> ApiResult<String>
{
	let name: String = name.trim().to_string();

	if name.is_empty() || name.chars().count() > 255
	{
		return Err(ApiError::bad_request(format!("{} name must be 1-255 characters", kind)));
	}

	Ok(name)
}

/// DECIMAL(5,2) between 0 and 100
fn valid_percent(value: Decimal) -> ApiResult<Decimal>
{
	if value < Decimal::ZERO || value > Decimal::ONE_HUNDRED
	{
		return Err(ApiError::bad_request("percent_allocation must be between 0 and 100"));
	}

	Ok(value.round_dp(2))
}

/// DECIMAL(20,8), not negative
fn valid_balance(value: Decimal) -> ApiResult<Decimal>
{
	if value < Decimal::ZERO || value >= Decimal::from(1_000_000_000_000i64)
	{
		return Err(ApiError::bad_request("balance must be between 0 and 999,999,999,999"));
	}

	Ok(value.round_dp(8))
}

async fn valid_sector(state: &AppState, sector: &str) -> ApiResult<()>
{
	if !table_sector::exists(&state.db, sector).await?
	{
		return Err(ApiError::bad_request(format!("Unknown sector: {}", sector)));
	}

	Ok(())
}

async fn valid_industry(state: &AppState, industry: &str) -> ApiResult<()>
{
	if !table_industry::exists(&state.db, industry).await?
	{
		return Err(ApiError::bad_request(format!("Unknown industry: {}", industry)));
	}

	Ok(())
}

/// The asset id named by exactly one of asset_id / cik / coingecko_id
async fn find_asset_id(
	state: &AppState,
	asset_id: Option<i32>,
	cik: Option<&str>,
	coingecko_id: Option<&str>,
) -> ApiResult<i32>
{
	let found: Option<i32> = match (asset_id, cik, coingecko_id)
	{
		(Some(asset_id), None, None) => state.service_asset.asset_id(&format!("/asset/{}", asset_id)).await?,
		(None, Some(cik), None) =>
		{
			let cik: String = normalize_cik(cik).ok_or_else(|| ApiError::bad_request("Invalid cik"))?;

			state.service_asset.asset_id(&format!("/asset/security/{}", cik)).await?
		}
		(None, None, Some(coingecko_id)) =>
		{
			let coingecko_id: String = sanitize_coingecko_id(coingecko_id).ok_or_else(
				|| ApiError::bad_request("Invalid coingecko_id")
			)?;

			state.service_asset.asset_id(&format!("/asset/cryptocurrency/{}", coingecko_id)).await?
		}
		_ => return Err(ApiError::bad_request("Provide exactly one of asset_id, cik, or coingecko_id")),
	};

	found.ok_or_else(|| ApiError::not_found("Asset not found"))
}

/// One batch call to each service: service-asset first, then the other two at the same time
async fn lookup_assets(state: &AppState, asset_ids: &[i32]) -> ApiResult<AssetLookups>
{
	let assets: Vec<AssetDetail> = state.service_asset.assets(asset_ids).await?;

	let ciks: Vec<String> = assets.iter().filter_map(|asset| asset.cik.clone()).collect();
	let coingecko_ids: Vec<String> = assets.iter().filter_map(|asset| asset.coingecko_id.clone()).collect();

	let (securities, cryptocurrencies): (Vec<SecurityDetail>, Vec<CryptocurrencyDetail>) = tokio::try_join!(
		state.service_security.securities(&ciks),
		state.service_cryptocurrency.cryptocurrencies(&coingecko_ids),
	)?;

	Ok(
		AssetLookups
		{
			assets: assets.into_iter().map(|asset| (asset.asset_id, asset)).collect(),
			securities: securities.into_iter().map(|security| (security.cik.clone(), security)).collect(),
			cryptocurrencies: cryptocurrencies.into_iter().map(
				|cryptocurrency| (cryptocurrency.coingecko_id.clone(), cryptocurrency)
			).collect(),
		}
	)
}

/// 404 (not 403) for portfolios the user does not own, so ids of other users' portfolios are not revealed
async fn owned(state: &AppState, user_id: i32, id: i32) -> ApiResult<PortfolioRow>
{
	table_portfolio::select_owned(&state.db, user_id, id).await?.ok_or_else(
		|| ApiError::not_found("Portfolio not found")
	)
}


/// GET /portfolio
async fn list(State(state): State<AppState>, ServiceUser(user_id): ServiceUser) -> ApiResult<Json<Vec<PortfolioRow>>>
{
	Ok(Json(table_portfolio::select_by_user(&state.db, user_id).await?))
}

/// POST /portfolio
async fn create(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	JsonBody(body): JsonBody<PortfolioBody>,
) -> ApiResult<(StatusCode, Json<PortfolioRow>)>
{
	let name: String = valid_name("Portfolio", &body.name)?;

	if table_portfolio::count_by_user(&state.db, user_id).await? >= MAX_PORTFOLIOS_PER_USER
	{
		return Err(ApiError::forbidden(format!("You can only create up to {} portfolios", MAX_PORTFOLIOS_PER_USER)));
	}

	let id: i32 = table_portfolio::insert(&state.db, user_id, &name).await?;

	Ok((StatusCode::CREATED, Json(owned(&state, user_id, id).await?)))
}

/**
* GET /portfolio/:id
*
* Positions come from this service's table. Their names and sectors come from service-asset, then their tickers and
* prices from service-security and symbols from service-cryptocurrency, both asked at the same time.
*/
async fn read(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<Json<PortfolioDetail>>
{
	let portfolio: PortfolioRow = owned(&state, user_id, id).await?;

	let rows: Vec<PositionRow> = table_position::select_by_portfolio(&state.db, id).await?;

	let targets: Vec<SectorAllocationRow> = table_sector_allocation::select_by_portfolio(&state.db, id).await?;

	let industry_targets: Vec<IndustryAllocationRow> = table_industry_allocation::select_by_portfolio(
		&state.db,
		id,
	).await?;

	let asset_ids: Vec<i32> = rows.iter().map(|row| row.asset_id).collect();

	let AssetLookups { assets, securities, cryptocurrencies } = lookup_assets(&state, &asset_ids).await?;

	let industry_sectors: HashMap<String, String> = table_industry::sectors(&state.db).await?;

	// Stock prices come from the candles; without service-candle only the other price sources are left
	let candle_prices: Vec<AssetPrice> = match &state.service_candle
	{
		Some(service_candle) => service_candle.prices(&asset_ids).await,
		None => Vec::new(),
	};

	let mut positions: Vec<PositionDetail> = Vec::with_capacity(rows.len());

	for row in rows
	{
		let asset: &AssetDetail = match assets.get(&row.asset_id)
		{
			Some(asset) => asset,
			None =>
			{
				eprintln!("service-asset has no asset {} (position {}), leaving it out", row.asset_id, row.id);

				continue;
			}
		};

		let security: Option<&SecurityDetail> = asset.cik.as_ref().and_then(|cik| securities.get(cik));

		let cryptocurrency: Option<&CryptocurrencyDetail> = asset.coingecko_id.as_ref().and_then(
			|coingecko_id| cryptocurrencies.get(coingecko_id)
		);

		positions.push(
			PositionDetail
			{
				id: row.id,
				asset_id: row.asset_id,
				balance: row.balance,
				percent_allocation: row.percent_allocation,
				actual_percent: None,
				effective_sector: row.industry_override.as_ref().and_then(
					|industry| industry_sectors.get(industry)
				).or(
					row.sector_override.as_ref()
				).unwrap_or(
					&asset.sector
				).clone(),
				effective_industry: row.industry_override.clone().unwrap_or_else(|| asset.industry.clone()),
				sector_override: row.sector_override,
				industry_override: row.industry_override,
				created: row.created,
				asset_type: asset.asset_type.clone(),
				name: asset.name.clone(),
				sector: asset.sector.clone(),
				industry: asset.industry.clone(),
				cik: asset.cik.clone(),
				price: candle_prices.iter().find(|candle| candle.asset_id == row.asset_id).map(|candle| candle.price).or_else(
					|| security.and_then(|security| security.price)
				).or_else(
					|| cryptocurrency.and_then(|cryptocurrency| cryptocurrency.price)
				),
				exchange: security.and_then(|security| security.exchange.clone()),
				coingecko_id: asset.coingecko_id.clone(),
				symbol: security.and_then(|security| security.ticker.clone()).or_else(
					|| cryptocurrency.map(|cryptocurrency| cryptocurrency.symbol.clone())
				),
			}
		);
	}

	// Actual percents are by value (balance x price); positions without a price are left out of the total
	let total_value: Decimal = positions.iter().filter_map(|p| p.price.map(|price| p.balance * price)).sum();

	if !total_value.is_zero()
	{
		for position in &mut positions
		{
			position.actual_percent = position.price.map(
				|price| position.balance * price * Decimal::ONE_HUNDRED / total_value
			);
		}
	}

	let mut sectors: BTreeMap<String, SectorSummary> = BTreeMap::new();

	for position in &positions
	{
		sectors.entry(position.effective_sector.clone()).or_insert_with(
			|| SectorSummary::empty(&position.effective_sector)
		).actual_percent += position.actual_percent.unwrap_or_default();
	}

	for target in targets
	{
		sectors.entry(target.sector.clone()).or_insert_with(
			|| SectorSummary::empty(&target.sector)
		).target_percent = Some(target.percent_allocation);
	}

	let mut industries: BTreeMap<String, IndustrySummary> = BTreeMap::new();

	for position in &positions
	{
		let sector: &String = match industry_sectors.get(&position.effective_industry)
		{
			// A position whose sector was overridden doesn't count towards its asset's industry in another sector
			Some(sector) if *sector == position.effective_sector => sector,
			_ => continue,
		};

		industries.entry(position.effective_industry.clone()).or_insert_with(
			|| IndustrySummary::empty(&position.effective_industry, sector)
		).actual_percent += position.actual_percent.unwrap_or_default();
	}

	// From percent of the portfolio to percent of the industry's sector
	for industry in industries.values_mut()
	{
		let sector_percent: Decimal = sectors[&industry.sector].actual_percent;

		if !sector_percent.is_zero()
		{
			industry.actual_percent = (industry.actual_percent * Decimal::ONE_HUNDRED / sector_percent).round_dp(2);
		}
	}

	// Rounded only now, so the sums above don't carry rounding errors
	for sector in sectors.values_mut()
	{
		sector.actual_percent = sector.actual_percent.round_dp(2);
	}

	for position in &mut positions
	{
		position.actual_percent = position.actual_percent.map(|percent| percent.round_dp(2));
	}

	for target in industry_targets
	{
		let sector: &str = industry_sectors.get(&target.industry).map_or("Other", String::as_str);

		industries.entry(target.industry.clone()).or_insert_with(
			|| IndustrySummary::empty(&target.industry, sector)
		).target_percent = Some(target.percent_allocation);
	}

	Ok(
		Json(
			PortfolioDetail
			{
				portfolio,
				total_percent_allocation: positions.iter().map(|p| p.percent_allocation).sum(),
				positions,
				sectors: sectors.into_values().collect(),
				industries: industries.into_values().collect(),
			}
		)
	)
}

/// PUT /portfolio/:id
async fn rename(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
	JsonBody(body): JsonBody<PortfolioBody>,
) -> ApiResult<Json<PortfolioRow>>
{
	let name: String = valid_name("Portfolio", &body.name)?;

	owned(&state, user_id, id).await?;

	table_portfolio::rename(&state.db, user_id, id, &name).await?;

	Ok(Json(owned(&state, user_id, id).await?))
}

/// DELETE /portfolio/:id
async fn remove(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<StatusCode>
{
	if !table_portfolio::delete(&state.db, user_id, id).await?
	{
		return Err(ApiError::not_found("Portfolio not found"));
	}

	Ok(StatusCode::NO_CONTENT)
}

/// POST /portfolio/:id/position
async fn create_position(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
	JsonBody(body): JsonBody<PositionCreate>,
) -> ApiResult<(StatusCode, Json<Value>)>
{
	owned(&state, user_id, id).await?;

	let percent_allocation: Decimal = valid_percent(body.percent_allocation)?;
	let balance: Decimal = valid_balance(body.balance)?;

	if let Some(sector) = &body.sector_override
	{
		valid_sector(&state, sector).await?;
	}

	let asset_id: i32 = find_asset_id(&state, body.asset_id, body.cik.as_deref(), body.coingecko_id.as_deref()).await?;

	if table_position::count_by_portfolio(&state.db, id).await? >= MAX_POSITIONS_PER_PORTFOLIO
	{
		return Err(
			ApiError::forbidden(
				format!("You can only create up to {} positions per portfolio", MAX_POSITIONS_PER_PORTFOLIO)
			)
		);
	}

	let position_id: i32 = table_position::insert(
		&state.db,
		id,
		asset_id,
		percent_allocation,
		balance,
		body.sector_override.as_deref(),
	).await.map_err(
		|error|
		{
			match ApiError::from(error)
			{
				ApiError::Conflict(_) => ApiError::conflict("This asset is already in the portfolio"),
				other => other,
			}
		}
	)?;

	Ok((StatusCode::CREATED, Json(json!({ "id": position_id, "asset_id": asset_id }))))
}

/// PUT /portfolio/:id/position/:position_id
async fn update_position(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, position_id)): PathParam<(i32, i32)>,
	JsonBody(body): JsonBody<PositionUpdate>,
) -> ApiResult<Json<Value>>
{
	owned(&state, user_id, id).await?;

	if !table_position::exists_in_portfolio(&state.db, id, position_id).await?
	{
		return Err(ApiError::not_found("Position not found"));
	}

	let percent_allocation: Option<Decimal> = body.percent_allocation.map(valid_percent).transpose()?;
	let balance: Option<Decimal> = body.balance.map(valid_balance).transpose()?;

	if let Some(Some(sector)) = &body.sector_override
	{
		valid_sector(&state, sector).await?;
	}

	if let Some(Some(industry)) = &body.industry_override
	{
		valid_industry(&state, industry).await?;
	}

	let mut sector_override: Option<Option<&str>> = body.sector_override.as_ref().map(|o| o.as_deref());
	let mut industry_override: Option<Option<&str>> = body.industry_override.as_ref().map(|o| o.as_deref());

	if percent_allocation.is_none() && balance.is_none() && sector_override.is_none() && industry_override.is_none()
	{
		return Err(
			ApiError::bad_request(
				"Nothing to update: provide percent_allocation, balance, sector_override or industry_override"
			)
		);
	}

	// Setting one override clears the other
	match (sector_override, industry_override)
	{
		(Some(Some(_)), Some(Some(_))) =>
		{
			return Err(ApiError::bad_request("Set sector_override or industry_override, not both"));
		}
		(Some(Some(_)), _) => industry_override = Some(None),
		(_, Some(Some(_))) => sector_override = Some(None),
		_ => {}
	}

	table_position::update(
		&state.db,
		id,
		position_id,
		percent_allocation,
		balance,
		sector_override,
		industry_override,
	).await?;

	Ok(Json(json!({ "message": "Position updated" })))
}

/// DELETE /portfolio/:id/position/:position_id
async fn delete_position(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, position_id)): PathParam<(i32, i32)>,
) -> ApiResult<StatusCode>
{
	owned(&state, user_id, id).await?;

	if !table_position::delete(&state.db, id, position_id).await?
	{
		return Err(ApiError::not_found("Position not found"));
	}

	Ok(StatusCode::NO_CONTENT)
}

/// GET /portfolio/:id/sector-allocation
async fn list_sector_allocations(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<Json<Vec<SectorAllocationRow>>>
{
	owned(&state, user_id, id).await?;

	Ok(Json(table_sector_allocation::select_by_portfolio(&state.db, id).await?))
}

/// PUT /portfolio/:id/sector-allocation/:sector  (create or update)
async fn set_sector_allocation(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, sector)): PathParam<(i32, String)>,
	JsonBody(body): JsonBody<SectorAllocationBody>,
) -> ApiResult<Json<SectorAllocationRow>>
{
	owned(&state, user_id, id).await?;

	valid_sector(&state, &sector).await?;

	let percent_allocation: Decimal = valid_percent(body.percent_allocation)?;

	let others: Decimal = table_sector_allocation::total_excluding(&state.db, id, &sector).await?;

	if others + percent_allocation > Decimal::ONE_HUNDRED
	{
		return Err(
			ApiError::bad_request(format!("Sector targets would total {}%, over 100%", others + percent_allocation))
		);
	}

	table_sector_allocation::upsert(&state.db, id, &sector, percent_allocation).await?;

	Ok(Json(SectorAllocationRow { sector, percent_allocation }))
}

/// DELETE /portfolio/:id/sector-allocation/:sector
async fn delete_sector_allocation(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, sector)): PathParam<(i32, String)>,
) -> ApiResult<StatusCode>
{
	owned(&state, user_id, id).await?;

	if !table_sector_allocation::delete(&state.db, id, &sector).await?
	{
		return Err(ApiError::not_found("No target set for this sector"));
	}

	Ok(StatusCode::NO_CONTENT)
}

/// PUT /portfolio/:id/industry-allocation/:industry  (create or update)
async fn set_industry_allocation(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, industry)): PathParam<(i32, String)>,
	JsonBody(body): JsonBody<IndustryAllocationBody>,
) -> ApiResult<Json<IndustryAllocationRow>>
{
	owned(&state, user_id, id).await?;

	valid_industry(&state, &industry).await?;

	let percent_allocation: Decimal = valid_percent(body.percent_allocation)?;

	let others: Decimal = table_industry_allocation::total_for_sector_excluding(
		&state.db,
		id,
		&industry,
	).await?;

	if others + percent_allocation > Decimal::ONE_HUNDRED
	{
		return Err(
			ApiError::bad_request(
				format!("Industry targets in this sector would total {}%, over 100%", others + percent_allocation)
			)
		);
	}

	table_industry_allocation::upsert(&state.db, id, &industry, percent_allocation).await?;

	Ok(Json(IndustryAllocationRow { industry, percent_allocation }))
}

/// DELETE /portfolio/:id/industry-allocation/:industry
async fn delete_industry_allocation(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam((id, industry)): PathParam<(i32, String)>,
) -> ApiResult<StatusCode>
{
	owned(&state, user_id, id).await?;

	if !table_industry_allocation::delete(&state.db, id, &industry).await?
	{
		return Err(ApiError::not_found("No target set for this industry"));
	}

	Ok(StatusCode::NO_CONTENT)
}


/**
* DB tests need APP__DATABASE__URL pointing at a scratch database where the other services have already set up their
* tables. Run with: cargo test -- --ignored --test-threads=1
*/
#[cfg(test)]
mod tests
{
	use std::env;
	use std::sync::{ Arc, Mutex };

	use axum::body::Body;
	use axum::extract::State as AxumState;
	use axum::http::{ HeaderMap, Request };
	use dotenvy::dotenv;
	use sqlx::MySqlPool;
	use tokio::net::TcpListener;
	use tower::ServiceExt;

	use super::*;
	use crate::service_candle::ServiceCandle;
	use crate::service_asset::ServiceAsset;
	use crate::service_cryptocurrency::ServiceCryptocurrency;
	use crate::service_security::ServiceSecurity;


	const SERVICE_KEY: &str = "test-service-key";
	const LOOKUP_KEY: &str = "lookup-key";

	type Requests = Arc<Mutex<Vec<(String, Value)>>>;

	/**
	* A stand-in for service-asset, service-security and service-cryptocurrency on a random port. Records every batch
	* request (path and body) and answers with the given asset, security and cryptocurrency rows.
	*/
	async fn fake_lookup_services(assets: Value, securities: Value, cryptocurrencies: Value) -> (String, Requests)
	{
		let requests: Requests = Arc::new(Mutex::new(Vec::new()));

		async fn lookup(
			AxumState((answer, path, requests)): AxumState<(Value, &'static str, Requests)>,
			headers: HeaderMap,
			Json(body): Json<Value>,
		) -> Result<Json<Value>, StatusCode>
		{
			if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer lookup-key")
			{
				return Err(StatusCode::UNAUTHORIZED);
			}

			requests.lock().unwrap().push((path.to_string(), body));

			Ok(Json(answer))
		}

		let app: Router = Router::new().route(
			"/asset/batch",
			post(lookup).with_state((assets, "/asset/batch", requests.clone())),
		).route(
			"/security/batch",
			post(lookup).with_state((securities, "/security/batch", requests.clone())),
		).route(
			"/cryptocurrency/batch",
			post(lookup).with_state((cryptocurrencies, "/cryptocurrency/batch", requests.clone())),
		);

		let listener: TcpListener = TcpListener::bind("127.0.0.1:0").await.unwrap();
		let url: String = format!("http://{}", listener.local_addr().unwrap());

		tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

		(url, requests)
	}

	fn state(db: &MySqlPool, asset_url: &str, security_url: &str, cryptocurrency_url: &str) -> AppState
	{
		AppState
		{
			db: db.clone(),
			service_key: Arc::from(SERVICE_KEY),
			service_asset: ServiceAsset::new(asset_url, LOOKUP_KEY).unwrap(),
			service_security: ServiceSecurity::new(security_url, LOOKUP_KEY).unwrap(),
			service_cryptocurrency: ServiceCryptocurrency::new(cryptocurrency_url, LOOKUP_KEY).unwrap(),
			service_candle: None,
		}
	}

	/**
	* A service-candle that prices one asset. Returns its URL.
	*/
	async fn fake_candles(asset_id: u64) -> String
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

	async fn get_portfolio(state: AppState, user_id: u64, portfolio_id: u64) -> (StatusCode, Value)
	{
		let request = Request::builder().uri(format!("/portfolio/{}", portfolio_id)).header(
			"authorization",
			format!("Bearer {}", SERVICE_KEY),
		).header(
			"x-user-id",
			user_id.to_string(),
		).body(
			Body::empty()
		).unwrap();

		let response = crate::app(state).oneshot(request).await.unwrap();

		let status: StatusCode = response.status();

		let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();

		(status, serde_json::from_slice(&bytes).unwrap())
	}

	/**
	* A user with a portfolio holding a security (60%, sector overridden to Energy) and a cryptocurrency (30%).
	* Returns (user id, portfolio id, security asset id, cryptocurrency asset id).
	*/
	async fn create_test_portfolio(db: &MySqlPool) -> (u64, u64, u64, u64)
	{
		delete_test_portfolio(db).await;

		let user_id: u64 = sqlx::query(
			"INSERT INTO user (email, password) VALUES ('service-portfolio-route-test@example.com', 'x')"
		).execute(
			db
		).await.unwrap().last_insert_id();

		let portfolio_id: u64 = sqlx::query("INSERT INTO portfolio (user_id, name) VALUES (?, 'Route Test')").bind(
			user_id
		).execute(
			db
		).await.unwrap().last_insert_id();

		let security_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Route Test Corp', 'security', 'Technology', 'Semiconductors')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		let cryptocurrency_asset_id: u64 = sqlx::query(
			r#"
				INSERT INTO asset (name, type, sector, industry)
				VALUES ('Portfolio Route Test Coin', 'cryptocurrency', 'DeFi', 'Other')
			"#
		).execute(
			db
		).await.unwrap().last_insert_id();

		sqlx::query(
			r#"
				INSERT INTO `position` (asset_id, portfolio_id, percent_allocation, balance, sector_override)
				VALUES (?, ?, 60, 10, 'Energy'), (?, ?, 30, 0.5, NULL)
			"#
		).bind(
			security_asset_id
		).bind(
			portfolio_id
		).bind(
			cryptocurrency_asset_id
		).bind(
			portfolio_id
		).execute(
			db
		).await.unwrap();

		(user_id, portfolio_id, security_asset_id, cryptocurrency_asset_id)
	}

	async fn delete_test_portfolio(db: &MySqlPool)
	{
		sqlx::query("DELETE FROM user WHERE email = 'service-portfolio-route-test@example.com'").execute(
			db
		).await.unwrap();

		sqlx::query("DELETE FROM asset WHERE name LIKE 'Portfolio Route Test%'").execute(db).await.unwrap();
	}

	async fn test_db() -> MySqlPool
	{
		dotenv().ok();

		let db: MySqlPool = MySqlPool::connect(&env::var("APP__DATABASE__URL").unwrap()).await.unwrap();

		crate::database_schema::prepare(&db).await.unwrap();

		db
	}

	#[tokio::test]
	#[ignore]
	async fn read_fills_positions_from_one_batch_call_per_service()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, cryptocurrency_asset_id) = create_test_portfolio(&db).await;

		let (url, requests) = fake_lookup_services(
			json!([
				{
					"asset_id": security_asset_id,
					"type": "security",
					"name": "Portfolio Route Test Corp",
					"sector": "Technology",
					"industry": "Semiconductors",
					"cik": "9999971",
					"coingecko_id": null,
				},
				{
					"asset_id": cryptocurrency_asset_id,
					"type": "cryptocurrency",
					"name": "Portfolio Route Test Coin",
					"sector": "DeFi",
					"industry": "Other",
					"cik": null,
					"coingecko_id": "route-test-coin",
				},
			]),
			json!([{ "cik": "9999971", "ticker": "RTC", "exchange": "NYSE", "price": 12.5 }]),
			json!([{ "coingecko_id": "route-test-coin", "symbol": "rtc", "price": 750 }]),
		).await;

		let (status, body) = get_portfolio(state(&db, &url, &url, &url), user_id, portfolio_id).await;

		assert_eq!(status, StatusCode::OK, "{}", body);

		let recorded: Vec<(String, Value)> = requests.lock().unwrap().clone();

		assert_eq!(recorded.len(), 3, "one batch call to each service: {:?}", recorded);
		assert_eq!(
			recorded[0],
			("/asset/batch".to_string(), json!({ "asset_ids": [security_asset_id, cryptocurrency_asset_id] })),
			"service-asset is asked first",
		);
		assert!(recorded.contains(&("/security/batch".to_string(), json!({ "ciks": ["9999971"] }))));
		assert!(
			recorded.contains(&("/cryptocurrency/batch".to_string(), json!({ "coingecko_ids": ["route-test-coin"] })))
		);

		let positions: &Vec<Value> = body["positions"].as_array().unwrap();

		assert_eq!(positions.len(), 2);

		let security: &Value = &positions[0];

		assert_eq!(security["asset_id"].as_u64(), Some(security_asset_id));
		assert_eq!(security["type"], "security");
		assert_eq!(security["name"], "Portfolio Route Test Corp");
		assert_eq!(security["sector"], "Technology");
		assert_eq!(security["effective_sector"], "Energy");
		assert_eq!(security["cik"], "9999971");
		assert_eq!(security["symbol"], "RTC");
		assert_eq!(security["exchange"], "NYSE");
		assert_eq!(security["price"], 12.5);
		assert!(security["coingecko_id"].is_null());

		let cryptocurrency: &Value = &positions[1];

		assert_eq!(cryptocurrency["asset_id"].as_u64(), Some(cryptocurrency_asset_id));
		assert_eq!(cryptocurrency["type"], "cryptocurrency");
		assert_eq!(cryptocurrency["effective_sector"], "DeFi");
		assert_eq!(cryptocurrency["coingecko_id"], "route-test-coin");
		assert_eq!(cryptocurrency["symbol"], "rtc");
		assert_eq!(cryptocurrency["price"], 750.0);

		// 10 x 12.5 = 125 of stock and 0.5 x 750 = 375 of coin, whatever the targets say (60 and 30)
		assert_eq!(security["actual_percent"], 25.0);
		assert_eq!(cryptocurrency["actual_percent"], 75.0);
		assert!(cryptocurrency["cik"].is_null());

		assert_eq!(body["total_percent_allocation"], 90.0);
		assert_eq!(
			body["sectors"],
			json!([
				{ "sector": "DeFi", "actual_percent": 75.0, "target_percent": null },
				{ "sector": "Energy", "actual_percent": 25.0, "target_percent": null },
			]),
		);

		delete_test_portfolio(&db).await;
	}

	#[tokio::test]
	#[ignore]
	async fn industry_targets_are_optional_and_shown_with_the_portfolio()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, _) = create_test_portfolio(&db).await;

		let (url, _) = fake_lookup_services(
			json!([{
				"asset_id": security_asset_id,
				"type": "security",
				"name": "Portfolio Route Test Corp",
				"sector": "Technology",
				"industry": "Oil & Gas Drilling",
				"cik": null,
				"coingecko_id": null,
			}]),
			json!([]),
			json!([]),
		).await;

		let app_state: AppState = state(&db, &url, &url, &url);

		let (_, body) = get_portfolio(app_state.clone(), user_id, portfolio_id).await;

		assert_eq!(body["industries"][0]["industry"], "Oil & Gas Drilling", "{}", body);
		assert!(body["industries"][0]["target_percent"].is_null());

		let request = Request::builder().method("PUT").uri(
			format!("/portfolio/{}/industry-allocation/Oil%20%26%20Gas%20Drilling", portfolio_id)
		).header(
			"authorization",
			format!("Bearer {}", SERVICE_KEY),
		).header(
			"x-user-id",
			user_id.to_string(),
		).header(
			"content-type",
			"application/json",
		).body(
			Body::from(r#"{"percent_allocation":25}"#)
		).unwrap();

		let response = crate::app(app_state.clone()).oneshot(request).await.unwrap();

		assert_eq!(response.status(), StatusCode::OK);

		let (_, body) = get_portfolio(app_state, user_id, portfolio_id).await;

		delete_test_portfolio(&db).await;

		assert_eq!(body["industries"][0]["target_percent"].as_f64(), Some(25.0), "{}", body);
	}

	async fn put_industry_target(
		app_state: AppState,
		user_id: u64,
		portfolio_id: u64,
		industry: &str,
		percent: u32,
	) -> StatusCode
	{
		let request = Request::builder().method("PUT").uri(
			format!("/portfolio/{}/industry-allocation/{}", portfolio_id, industry.replace(' ', "%20").replace('&', "%26"))
		).header(
			"authorization",
			format!("Bearer {}", SERVICE_KEY),
		).header(
			"x-user-id",
			user_id.to_string(),
		).header(
			"content-type",
			"application/json",
		).body(
			Body::from(format!(r#"{{"percent_allocation":{}}}"#, percent))
		).unwrap();

		crate::app(app_state).oneshot(request).await.unwrap().status()
	}

	#[tokio::test]
	#[ignore]
	async fn industry_targets_and_shares_are_per_sector()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, cryptocurrency_asset_id) = create_test_portfolio(&db).await;

		let (url, _) = fake_lookup_services(
			json!([
				{
					"asset_id": security_asset_id,
					"type": "security",
					"name": "Portfolio Route Test Corp",
					"sector": "Technology",
					"industry": "Semiconductors",
					"cik": "9999971",
					"coingecko_id": null,
				},
				{
					"asset_id": cryptocurrency_asset_id,
					"type": "cryptocurrency",
					"name": "Portfolio Route Test Coin",
					"sector": "DeFi",
					"industry": "Layer 1",
					"cik": null,
					"coingecko_id": "route-test-coin",
				},
			]),
			json!([{ "cik": "9999971", "ticker": "RTC", "exchange": "NYSE", "price": 10 }]),
			json!([{ "coingecko_id": "route-test-coin", "symbol": "rtc", "price": 100 }]),
		).await;

		let app_state: AppState = state(&db, &url, &url, &url);

		// Each sector has its own 100%
		for (industry, percent) in [("Layer 1", 50), ("Layer 2", 50), ("Aerospace & Defense", 100)]
		{
			let status = put_industry_target(app_state.clone(), user_id, portfolio_id, industry, percent).await;

			assert_eq!(status, StatusCode::OK, "{}", industry);
		}

		let over = put_industry_target(app_state.clone(), user_id, portfolio_id, "Oracle", 1).await;

		let (_, body) = get_portfolio(app_state, user_id, portfolio_id).await;

		delete_test_portfolio(&db).await;

		assert_eq!(over, StatusCode::BAD_REQUEST);

		let layer_1 = body["industries"].as_array().unwrap().iter().find(|i| i["industry"] == "Layer 1").unwrap();

		// The coin is 30% of the portfolio and all of the DeFi sector
		assert_eq!(layer_1["sector"], "DeFi", "{}", body);
		assert_eq!(layer_1["actual_percent"].as_f64(), Some(100.0), "{}", body);

		// Overridden into Energy, so the stock no longer counts as Semiconductors
		assert!(!body["industries"].as_array().unwrap().iter().any(|i| i["industry"] == "Semiconductors"), "{}", body);
	}

	#[tokio::test]
	#[ignore]
	async fn the_candle_price_is_the_holdings_price()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, _) = create_test_portfolio(&db).await;

		let (url, _) = fake_lookup_services(
			json!([{
				"asset_id": security_asset_id,
				"type": "security",
				"name": "Portfolio Route Test Corp",
				"sector": "Technology",
				"industry": "Semiconductors",
				"cik": "9999971",
				"coingecko_id": null,
			}]),
			json!([{ "cik": "9999971", "ticker": "RTC", "exchange": "NYSE", "price": null }]),
			json!([]),
		).await;

		let mut app_state: AppState = state(&db, &url, &url, &url);

		app_state.service_candle = Some(
			ServiceCandle::new(&fake_candles(security_asset_id).await, "unused").unwrap()
		);

		let (_, body) = get_portfolio(app_state, user_id, portfolio_id).await;

		delete_test_portfolio(&db).await;

		assert_eq!(body["positions"][0]["price"], 201.5, "{}", body);
		assert_eq!(body["positions"][0]["actual_percent"], 100.0, "{}", body);
	}

	async fn put_position(app_state: AppState, user_id: u64, path: &str, body: &str) -> StatusCode
	{
		let request = Request::builder().method("PUT").uri(path).header(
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

		crate::app(app_state).oneshot(request).await.unwrap().status()
	}

	#[tokio::test]
	#[ignore]
	async fn an_industry_override_moves_a_position_to_that_industry_and_sector()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, _) = create_test_portfolio(&db).await;

		let (url, _) = fake_lookup_services(
			json!([{
				"asset_id": security_asset_id,
				"type": "security",
				"name": "Portfolio Route Test Corp",
				"sector": "Technology",
				"industry": "Semiconductors",
				"cik": "9999971",
				"coingecko_id": null,
			}]),
			json!([{ "cik": "9999971", "ticker": "RTC", "exchange": "NYSE", "price": 10 }]),
			json!([{ "coingecko_id": "route-test-coin", "symbol": "rtc", "price": 100 }]),
		).await;

		let app_state: AppState = state(&db, &url, &url, &url);

		let (position_id,): (i32,) = sqlx::query_as(
			"SELECT id FROM `position` WHERE portfolio_id = ? AND asset_id = ?"
		).bind(
			portfolio_id
		).bind(
			security_asset_id
		).fetch_one(
			&db
		).await.unwrap();

		let path: String = format!("/portfolio/{}/position/{}", portfolio_id, position_id);

		let both = put_position(
			app_state.clone(),
			user_id,
			&path,
			r#"{"sector_override":"Energy","industry_override":"Aerospace & Defense"}"#,
		).await;

		let set = put_position(
			app_state.clone(),
			user_id,
			&path,
			r#"{"industry_override":"Aerospace & Defense"}"#,
		).await;

		let (_, body) = get_portfolio(app_state.clone(), user_id, portfolio_id).await;

		// The test position starts with an Energy sector override, which the industry override replaced
		let position = body["positions"][0].clone();

		let cleared_by_sector = put_position(app_state.clone(), user_id, &path, r#"{"sector_override":"Energy"}"#).await;

		let (_, after) = get_portfolio(app_state, user_id, portfolio_id).await;

		delete_test_portfolio(&db).await;

		assert_eq!(both, StatusCode::BAD_REQUEST);
		assert_eq!(set, StatusCode::OK);
		assert_eq!(position["effective_industry"], "Aerospace & Defense", "{}", body);
		assert_eq!(position["effective_sector"], "Industrials", "{}", body);
		assert!(position["sector_override"].is_null(), "{}", body);
		assert_eq!(body["industries"][0]["industry"], "Aerospace & Defense", "{}", body);
		assert_eq!(body["industries"][0]["actual_percent"].as_f64(), Some(100.0), "{}", body);

		assert_eq!(cleared_by_sector, StatusCode::OK);
		assert!(after["positions"][0]["industry_override"].is_null(), "{}", after);
		assert_eq!(after["positions"][0]["effective_sector"], "Energy", "{}", after);
	}

	#[tokio::test]
	#[ignore]
	async fn read_answers_503_when_a_lookup_service_is_down()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, security_asset_id, _) = create_test_portfolio(&db).await;

		let (url, _) = fake_lookup_services(
			json!([
				{
					"asset_id": security_asset_id,
					"type": "security",
					"name": "Portfolio Route Test Corp",
					"sector": "Technology",
					"industry": "Semiconductors",
					"cik": "9999971",
					"coingecko_id": null,
				},
			]),
			json!([]),
			json!([]),
		).await;

		let (status, _) = get_portfolio(state(&db, &url, "http://127.0.0.1:1", &url), user_id, portfolio_id).await;

		assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

		let (status, _) = get_portfolio(state(&db, "http://127.0.0.1:1", &url, &url), user_id, portfolio_id).await;

		assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

		delete_test_portfolio(&db).await;
	}

	#[tokio::test]
	#[ignore]
	async fn read_of_an_empty_portfolio_asks_no_service()
	{
		let db: MySqlPool = test_db().await;
		let (user_id, portfolio_id, _, _) = create_test_portfolio(&db).await;

		sqlx::query("DELETE FROM `position` WHERE portfolio_id = ?").bind(portfolio_id).execute(&db).await.unwrap();

		let down: &str = "http://127.0.0.1:1";

		let (status, body) = get_portfolio(state(&db, down, down, down), user_id, portfolio_id).await;

		assert_eq!(status, StatusCode::OK, "{}", body);
		assert_eq!(body["positions"], json!([]));

		delete_test_portfolio(&db).await;
	}
}
