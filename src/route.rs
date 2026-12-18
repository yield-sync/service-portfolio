use std::collections::BTreeMap;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{ get, post, put };
use axum::{ Json, Router };
use rust_decimal::Decimal;
use serde::{ Deserialize, Deserializer, Serialize };
use serde_json::{ json, Value };

use crate::auth::ServiceUser;
use crate::database::table_portfolio::{ self, PortfolioRow, MAX_PORTFOLIOS_PER_USER };
use crate::database::table_position::{ self, PositionDetail, MAX_POSITIONS_PER_PORTFOLIO };
use crate::database::table_sector;
use crate::database::table_sector_allocation::{ self, SectorAllocationRow };
use crate::error::{ ApiError, ApiResult, JsonBody, PathParam };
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
}

#[derive(Deserialize)]
struct SectorAllocationBody
{
	percent_allocation: Decimal,
}

#[derive(Serialize)]
struct SectorSummary
{
	sector: String,
	/// Sum of position allocations in this sector (sector_override wins over the asset's sector)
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
struct PortfolioDetail
{
	portfolio: PortfolioRow,
	positions: Vec<PositionDetail>,
	total_percent_allocation: Decimal,
	sectors: Vec<SectorSummary>,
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
	)
}


fn valid_name(name: &str) -> ApiResult<String>
{
	let name: String = name.trim().to_string();

	if name.is_empty() || name.chars().count() > 255
	{
		return Err(ApiError::bad_request("Portfolio name must be 1-255 characters"));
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
	let name: String = valid_name(&body.name)?;

	if table_portfolio::count_by_user(&state.db, user_id).await? >= MAX_PORTFOLIOS_PER_USER
	{
		return Err(ApiError::forbidden(format!("You can only create up to {} portfolios", MAX_PORTFOLIOS_PER_USER)));
	}

	let id: i32 = table_portfolio::insert(&state.db, user_id, &name).await?;

	Ok((StatusCode::CREATED, Json(owned(&state, user_id, id).await?)))
}

/// GET /portfolio/:id
async fn read(
	State(state): State<AppState>,
	ServiceUser(user_id): ServiceUser,
	PathParam(id): PathParam<i32>,
) -> ApiResult<Json<PortfolioDetail>>
{
	let portfolio: PortfolioRow = owned(&state, user_id, id).await?;

	let positions: Vec<PositionDetail> = table_position::select_detail_by_portfolio(&state.db, id).await?;

	let targets: Vec<SectorAllocationRow> = table_sector_allocation::select_by_portfolio(&state.db, id).await?;

	let mut sectors: BTreeMap<String, SectorSummary> = BTreeMap::new();

	for position in &positions
	{
		sectors.entry(position.effective_sector.clone()).or_insert_with(
			|| SectorSummary::empty(&position.effective_sector)
		).actual_percent += position.percent_allocation;
	}

	for target in targets
	{
		sectors.entry(target.sector.clone()).or_insert_with(
			|| SectorSummary::empty(&target.sector)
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
	let name: String = valid_name(&body.name)?;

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

	let asset_id: Option<i32> = match (body.asset_id, body.cik.as_deref(), body.coingecko_id.as_deref())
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

	let asset_id: i32 = asset_id.ok_or_else(|| ApiError::not_found("Asset not found"))?;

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

	if percent_allocation.is_none() && balance.is_none() && body.sector_override.is_none()
	{
		return Err(ApiError::bad_request("Nothing to update: provide percent_allocation, balance, or sector_override"));
	}

	table_position::update(
		&state.db,
		id,
		position_id,
		percent_allocation,
		balance,
		body.sector_override.as_ref().map(|o| o.as_deref()),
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
