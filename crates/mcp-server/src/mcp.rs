//! Official MCP Server (`rmcp`) tool router exposing all 17 v0.1 AutoCAD tools.

use crate::service::{AutoCadMcpService, DirectMutationOutcome};
use planner::{ExecutionReport, OperationPlan};
use project_schema::{
    BlocksResult, CadOperation, CircleSpec, DrawingInfo, EntityModification, EntityQueryFilter,
    InspectEntitiesResult, LayersResult, LineSpec, OpenDrawingsResult, PolylineSpec,
    QueryEntitiesResult, RemoteStatusResult, RollbackResult, SelectionResult, StructuredError,
};
use rmcp::{
    handler::server::{
        router::tool::ToolRouter,
        wrapper::{Json, Parameters},
    },
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router, ErrorData, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;
use validation::ValidationReport;

fn to_mcp_error(err: StructuredError) -> ErrorData {
    let data = serde_json::to_value(&err).ok();
    ErrorData::invalid_params(err.to_string(), data)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct InspectEntitiesArgs {
    /// List of 1..=200 hexadecimal DWG handles to inspect.
    pub handles: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema, Default)]
pub struct QueryEntitiesArgs {
    /// Optional query filter (entity types, layers, 2D bounding window, space, limit, offset).
    #[serde(flatten)]
    pub filter: EntityQueryFilter,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateLinesArgs {
    /// Optional drawing_token from drawing_info to guard against drawing switches.
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 line definitions in WCS coordinates.
    pub lines: Vec<LineSpec>,
    /// If true, run Inspect/Validate/Plan/Preview without mutating AutoCAD.
    #[serde(default)]
    pub dry_run: bool,
    /// Required true when the batch exceeds the high-risk entity threshold.
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreatePolylinesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 LWPolyline definitions.
    pub polylines: Vec<PolylineSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateCirclesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 Circle definitions.
    pub circles: Vec<CircleSpec>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ModifyEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 entity modifications addressed by hexadecimal DWG handle.
    pub modifications: Vec<EntityModification>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteEntitiesArgs {
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// 1..=500 hexadecimal DWG handles to delete (locked layers and Xrefs are protected).
    pub handles: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// Required true when deleting more than 5 entities or across >= 3 layers.
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlanOperationsArgs {
    /// Optional drawing_token from drawing_info.
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Human-readable intent of this operation batch.
    #[serde(default)]
    pub description: Option<String>,
    /// Ordered list of typed CAD operations to validate and preview.
    pub operations: Vec<CadOperation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateOperationsArgs {
    /// Validate an existing plan by ID, or omit and supply `operations`.
    #[serde(default)]
    pub plan_id: Option<String>,
    /// Raw CAD operations to validate if `plan_id` is omitted.
    #[serde(default)]
    pub operations: Option<Vec<CadOperation>>,
    /// When true (default), checks live AutoCAD layers and entity handles for locks/Xrefs.
    #[serde(default = "default_true")]
    pub check_live_drawing: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ExecuteOperationsArgs {
    /// Plan ID returned by `plan_operations`.
    pub plan_id: String,
    /// Set true to confirm execution of a plan classified as HIGH RISK.
    #[serde(default)]
    pub confirm_high_risk: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RollbackOperationsArgs {
    /// Execution ID returned by `execute_operations` or a direct mutation tool.
    pub execution_id: String,
    #[serde(default)]
    pub drawing_token: Option<String>,
    /// Set true to override ROLLBACK_CONFLICT if affected entities were modified after execution.
    #[serde(default)]
    pub force: bool,
}

/// MCP Server handler exposing AutoCAD tools over stdio (or future remote transport).
#[derive(Clone)]
pub struct AutoCadMcpServer {
    service: AutoCadMcpService,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl AutoCadMcpServer {
    pub fn new(service: AutoCadMcpService) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
        }
    }

    pub fn service(&self) -> &AutoCadMcpService {
        &self.service
    }

    #[tool(
        name = "remote_status",
        description = "Check connection status, AutoCAD version, bridge version, permission mode, and active drawing count."
    )]
    async fn remote_status(&self) -> Result<Json<RemoteStatusResult>, ErrorData> {
        self.service
            .remote_status()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "drawing_info",
        description = "Read metadata for the active AutoCAD drawing including units, extents, UCS, revision, and drawing_token."
    )]
    async fn drawing_info(&self) -> Result<Json<DrawingInfo>, ErrorData> {
        self.service
            .drawing_info()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_open_drawings",
        description = "List all open drawings in the current AutoCAD session with active/read-only/modified status."
    )]
    async fn list_open_drawings(&self) -> Result<Json<OpenDrawingsResult>, ErrorData> {
        self.service
            .list_open_drawings()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "get_selection",
        description = "Read entities currently selected (PickFirst / implied selection) in the active AutoCAD drawing."
    )]
    async fn get_selection(&self) -> Result<Json<SelectionResult>, ErrorData> {
        self.service
            .get_selection()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "inspect_entities",
        description = "Inspect detailed geometry, layer, bounds, lock/Xref flags, and persistent IDs for specific DWG handles."
    )]
    async fn inspect_entities(
        &self,
        Parameters(args): Parameters<InspectEntitiesArgs>,
    ) -> Result<Json<InspectEntitiesResult>, ErrorData> {
        self.service
            .inspect_entities(args.handles)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "query_entities",
        description = "Query entities in the active drawing filtered by type, layer, 2D bounding window, space, limit, and offset."
    )]
    async fn query_entities(
        &self,
        Parameters(args): Parameters<QueryEntitiesArgs>,
    ) -> Result<Json<QueryEntitiesResult>, ErrorData> {
        self.service
            .query_entities(args.filter)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_layers",
        description = "List all layers in the active drawing with color, linetype, lineweight, on/off, frozen, locked, and Xref status."
    )]
    async fn list_layers(&self) -> Result<Json<LayersResult>, ErrorData> {
        self.service
            .list_layers()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "list_blocks",
        description = "List block definitions in the active drawing including attribute tags, nested blocks, Xref, and dynamic flags."
    )]
    async fn list_blocks(&self) -> Result<Json<BlocksResult>, ErrorData> {
        self.service
            .list_blocks()
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_lines",
        description = "Create 1..=500 LINE entities via the validated transactional pipeline (supports dry_run preview and rollback)."
    )]
    async fn create_lines(
        &self,
        Parameters(args): Parameters<CreateLinesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .create_lines(
                args.drawing_token,
                args.lines,
                args.dry_run,
                args.confirm_high_risk,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_polylines",
        description = "Create 1..=500 LWPOLYLINE entities (open or closed, optional bulge/elevation) via the validated transactional pipeline."
    )]
    async fn create_polylines(
        &self,
        Parameters(args): Parameters<CreatePolylinesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .create_polylines(
                args.drawing_token,
                args.polylines,
                args.dry_run,
                args.confirm_high_risk,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "create_circles",
        description = "Create 1..=500 CIRCLE entities via the validated transactional pipeline."
    )]
    async fn create_circles(
        &self,
        Parameters(args): Parameters<CreateCirclesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .create_circles(
                args.drawing_token,
                args.circles,
                args.dry_run,
                args.confirm_high_risk,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "modify_entities",
        description = "Modify existing entities by DWG handle (layer, color, translate, rotate_z, scale, circle radius). Refuses locked layers and Xrefs."
    )]
    async fn modify_entities(
        &self,
        Parameters(args): Parameters<ModifyEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .modify_entities(
                args.drawing_token,
                args.modifications,
                args.dry_run,
                args.confirm_high_risk,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "delete_entities",
        description = "Delete existing entities by DWG handle inside a rollback-capable transaction. Refuses locked layers and Xrefs."
    )]
    async fn delete_entities(
        &self,
        Parameters(args): Parameters<DeleteEntitiesArgs>,
    ) -> Result<Json<DirectMutationOutcome>, ErrorData> {
        self.service
            .delete_entities(
                args.drawing_token,
                args.handles,
                args.dry_run,
                args.confirm_high_risk,
            )
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "plan_operations",
        description = "Stage 4-5: Inspect live drawing state, validate a batch of CAD operations, and return a deterministic plan_id and preview without mutating DWG."
    )]
    async fn plan_operations(
        &self,
        Parameters(args): Parameters<PlanOperationsArgs>,
    ) -> Result<Json<OperationPlan>, ErrorData> {
        self.service
            .plan_operations(args.drawing_token, args.description, args.operations)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "validate_operations",
        description = "Validate a plan_id or raw list of CAD operations against geometry, coordinate, locked-layer, and Xref safety rules."
    )]
    async fn validate_operations(
        &self,
        Parameters(args): Parameters<ValidateOperationsArgs>,
    ) -> Result<Json<ValidationReport>, ErrorData> {
        self.service
            .validate_operations_tool(args.plan_id, args.operations, args.check_live_drawing)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "execute_operations",
        description = "Stage 6-8: Atomically execute a validated plan_id inside an AutoCAD Transaction, re-read affected handles to verify actual state, and return a rollback-capable report."
    )]
    async fn execute_operations(
        &self,
        Parameters(args): Parameters<ExecuteOperationsArgs>,
    ) -> Result<Json<ExecutionReport>, ErrorData> {
        self.service
            .execute_operations(&args.plan_id, args.confirm_high_risk)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }

    #[tool(
        name = "rollback_operations",
        description = "Atomically undo a previously executed batch by execution_id (detects ROLLBACK_CONFLICT if entities changed afterward unless force=true) and verify restoration."
    )]
    async fn rollback_operations(
        &self,
        Parameters(args): Parameters<RollbackOperationsArgs>,
    ) -> Result<Json<RollbackResult>, ErrorData> {
        self.service
            .rollback_operations(args.execution_id, args.drawing_token, args.force)
            .await
            .map(Json)
            .map_err(to_mcp_error)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for AutoCadMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "mcp-autocad",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "MCP_AutoCAD (KTS Data) connects AI assistants to Autodesk AutoCAD. \
                 Always inspect the active drawing first (`remote_status`, `drawing_info`) \
                 and use `plan_operations` -> `execute_operations` (or `dry_run: true`) for safe, \
                 verified, rollback-capable CAD edits.",
            )
    }
}
