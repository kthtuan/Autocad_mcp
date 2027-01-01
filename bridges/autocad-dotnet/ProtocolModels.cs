using System.Text.Json;
using System.Text.Json.Serialization;

namespace KtsData.AutoCadMcp.Bridge;

public static class ProtocolJson
{
    public const uint ProtocolVersion = 1;
    public const int MaxFrameBytes = 32 * 1024 * 1024;
    public const string BridgeVersion = "0.3.0-alpha.14";

    public static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
        WriteIndented = false,
        NumberHandling = JsonNumberHandling.Strict
    };
}

public sealed class BridgeRequest
{
    [JsonPropertyName("protocol_version")]
    public uint ProtocolVersion { get; set; }

    [JsonPropertyName("request_id")]
    public string RequestId { get; set; } = string.Empty;

    [JsonPropertyName("method")]
    public string Method { get; set; } = string.Empty;

    [JsonPropertyName("timeout_ms")]
    public ulong TimeoutMs { get; set; } = 15000;

    [JsonPropertyName("params")]
    public JsonElement Params { get; set; }
}

public sealed class StageTimingsDto
{
    [JsonPropertyName("bridge_request_read_ms")]
    public double BridgeRequestReadMs { get; set; }

    [JsonPropertyName("bridge_dispatch_wait_ms")]
    public double BridgeDispatchWaitMs { get; set; }

    [JsonPropertyName("autocad_read_ms")]
    public double AutocadReadMs { get; set; }

    [JsonPropertyName("autocad_execute_ms")]
    public double AutocadExecuteMs { get; set; }

    [JsonPropertyName("bridge_serialize_ms")]
    public double BridgeSerializeMs { get; set; }

    [JsonPropertyName("bridge_total_ms")]
    public double BridgeTotalMs { get; set; }

    [JsonPropertyName("ipc_roundtrip_ms")]
    public double IpcRoundtripMs { get; set; }

    [JsonPropertyName("rust_processing_ms")]
    public double RustProcessingMs { get; set; }

    [JsonPropertyName("total_tool_wall_ms")]
    public double TotalToolWallMs { get; set; }
}

public sealed class BridgeResponse
{
    [JsonPropertyName("protocol_version")]
    public uint ProtocolVersion { get; set; } = ProtocolJson.ProtocolVersion;

    [JsonPropertyName("request_id")]
    public string RequestId { get; set; } = string.Empty;

    [JsonPropertyName("ok")]
    public bool Ok { get; set; }

    [JsonPropertyName("result")]
    public object? Result { get; set; }

    [JsonPropertyName("error")]
    public StructuredError? Error { get; set; }

    [JsonPropertyName("duration_ms")]
    public ulong DurationMs { get; set; }

    [JsonPropertyName("timings")]
    public StageTimingsDto? Timings { get; set; }
}

public sealed class StructuredError
{
    [JsonPropertyName("code")]
    public string Code { get; set; } = "INTERNAL_ERROR";

    [JsonPropertyName("message")]
    public string Message { get; set; } = string.Empty;

    [JsonPropertyName("handle")]
    public string? Handle { get; set; }

    [JsonPropertyName("layer")]
    public string? Layer { get; set; }

    [JsonPropertyName("details")]
    public object? Details { get; set; }

    public static StructuredError Create(string code, string message, string? handle = null, string? layer = null) =>
        new() { Code = code, Message = message, Handle = handle, Layer = layer };
}

public sealed class BridgeException : Exception
{
    public StructuredError Structured { get; }

    public BridgeException(string code, string message, string? handle = null, string? layer = null)
        : base(message)
    {
        Structured = StructuredError.Create(code, message, handle, layer);
    }
}

public sealed class Point3DDto
{
    [JsonPropertyName("x")]
    public double X { get; set; }

    [JsonPropertyName("y")]
    public double Y { get; set; }

    [JsonPropertyName("z")]
    public double Z { get; set; }
}

public sealed class PolylineVertexDto
{
    [JsonPropertyName("x")]
    public double X { get; set; }

    [JsonPropertyName("y")]
    public double Y { get; set; }

    [JsonPropertyName("bulge")]
    public double Bulge { get; set; }

    [JsonPropertyName("start_width")]
    public double? StartWidth { get; set; }

    [JsonPropertyName("end_width")]
    public double? EndWidth { get; set; }
}

public sealed class BoundingBox3DDto
{
    [JsonPropertyName("min")]
    public Point3DDto Min { get; set; } = new();

    [JsonPropertyName("max")]
    public Point3DDto Max { get; set; } = new();
}

public sealed class CoordinateSystemDto
{
    [JsonPropertyName("kind")]
    public string Kind { get; set; } = "wcs";

    [JsonPropertyName("origin")]
    public Point3DDto Origin { get; set; } = new();

    [JsonPropertyName("x_axis")]
    public Point3DDto XAxis { get; set; } = new() { X = 1 };

    [JsonPropertyName("y_axis")]
    public Point3DDto YAxis { get; set; } = new() { Y = 1 };

    [JsonPropertyName("z_axis")]
    public Point3DDto ZAxis { get; set; } = new() { Z = 1 };
}

public sealed class CadEntityDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("persistent_id")]
    public string? PersistentId { get; set; }

    [JsonPropertyName("kts_object_id")]
    public string? KtsObjectId { get; set; }

    [JsonPropertyName("entity_type")]
    public object EntityType { get; set; } = "line";

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("color_index")]
    public int? ColorIndex { get; set; }

    [JsonPropertyName("linetype")]
    public string? Linetype { get; set; }

    [JsonPropertyName("lineweight")]
    public int? Lineweight { get; set; }

    [JsonPropertyName("space")]
    public string Space { get; set; } = "model_space";

    [JsonPropertyName("is_from_xref")]
    public bool IsFromXref { get; set; }

    [JsonPropertyName("is_on_locked_layer")]
    public bool IsOnLockedLayer { get; set; }

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }

    [JsonPropertyName("geometry")]
    public Dictionary<string, object?> Geometry { get; set; } = new();

    [JsonPropertyName("source_entity_handle")]
    public string? SourceEntityHandle { get; set; }

    [JsonPropertyName("parent_block_handle")]
    public string? ParentBlockHandle { get; set; }

    [JsonPropertyName("parent_block_name")]
    public string? ParentBlockName { get; set; }

    [JsonPropertyName("block_instance_path")]
    public List<string>? BlockInstancePath { get; set; }

    [JsonPropertyName("block_name_path")]
    public List<string>? BlockNamePath { get; set; }

    [JsonPropertyName("block_depth")]
    public int? BlockDepth { get; set; }

    [JsonPropertyName("metadata")]
    public Dictionary<string, object?> Metadata { get; set; } = new();
}

public sealed class ViewportInfoDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("number")]
    public int Number { get; set; }

    [JsonPropertyName("center")]
    public Point3DDto Center { get; set; } = new();

    [JsonPropertyName("width")]
    public double Width { get; set; }

    [JsonPropertyName("height")]
    public double Height { get; set; }

    [JsonPropertyName("view_center")]
    public Point3DDto ViewCenter { get; set; } = new();

    [JsonPropertyName("view_height")]
    public double ViewHeight { get; set; }

    [JsonPropertyName("custom_scale")]
    public double CustomScale { get; set; }

    [JsonPropertyName("locked")]
    public bool Locked { get; set; }

    [JsonPropertyName("standard_scale")]
    public string? StandardScale { get; set; }

    [JsonPropertyName("is_on")]
    public bool? IsOn { get; set; }

    [JsonPropertyName("layer")]
    public string? Layer { get; set; }

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }
}

public sealed class PlotMarginsMmDto
{
    [JsonPropertyName("left")]
    public double Left { get; set; }

    [JsonPropertyName("bottom")]
    public double Bottom { get; set; }

    [JsonPropertyName("right")]
    public double Right { get; set; }

    [JsonPropertyName("top")]
    public double Top { get; set; }
}

public sealed class LayoutInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("is_model_space")]
    public bool IsModelSpace { get; set; }

    [JsonPropertyName("is_active")]
    public bool IsActive { get; set; }

    [JsonPropertyName("tab_order")]
    public int TabOrder { get; set; }

    [JsonPropertyName("entity_count")]
    public ulong EntityCount { get; set; }

    [JsonPropertyName("viewports")]
    public List<ViewportInfoDto> Viewports { get; set; } = new();

    [JsonPropertyName("canonical_media_name")]
    public string? CanonicalMediaName { get; set; }

    [JsonPropertyName("paper_width_mm")]
    public double? PaperWidthMm { get; set; }

    [JsonPropertyName("paper_height_mm")]
    public double? PaperHeightMm { get; set; }

    [JsonPropertyName("plot_paper_units")]
    public string? PlotPaperUnits { get; set; }

    [JsonPropertyName("plot_margins_mm")]
    public PlotMarginsMmDto? PlotMarginsMm { get; set; }

    [JsonPropertyName("printable_bounds")]
    public BoundingBox3DDto? PrintableBounds { get; set; }

    [JsonPropertyName("plot_rotation")]
    public string? PlotRotation { get; set; }

    [JsonPropertyName("plot_style_sheet")]
    public string? PlotStyleSheet { get; set; }

    [JsonPropertyName("plot_scale_numerator")]
    public double? PlotScaleNumerator { get; set; }

    [JsonPropertyName("plot_scale_denominator")]
    public double? PlotScaleDenominator { get; set; }

    [JsonPropertyName("suggested_table_zone")]
    public BoundingBox3DDto? SuggestedTableZone { get; set; }

    [JsonPropertyName("paper_space_write_enabled")]
    public bool PaperSpaceWriteEnabled { get; set; }
}

public sealed class TextStyleInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("font_name")]
    public string FontName { get; set; } = string.Empty;

    [JsonPropertyName("big_font_name")]
    public string? BigFontName { get; set; }

    [JsonPropertyName("text_size")]
    public double TextSize { get; set; }

    [JsonPropertyName("width_factor")]
    public double WidthFactor { get; set; }

    [JsonPropertyName("is_annotative")]
    public bool IsAnnotative { get; set; }

    [JsonPropertyName("is_current")]
    public bool IsCurrent { get; set; }
}

public sealed class DimStyleInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("text_style")]
    public string? TextStyle { get; set; }

    [JsonPropertyName("text_height")]
    public double TextHeight { get; set; }

    [JsonPropertyName("arrow_size")]
    public double ArrowSize { get; set; }

    [JsonPropertyName("dim_scale")]
    public double DimScale { get; set; }

    [JsonPropertyName("is_current")]
    public bool IsCurrent { get; set; }
}

public sealed class TableStyleInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("is_current")]
    public bool IsCurrent { get; set; }
}

public sealed class LinetypeInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("description")]
    public string Description { get; set; } = string.Empty;

    [JsonPropertyName("pattern_length")]
    public double PatternLength { get; set; }

    [JsonPropertyName("is_current")]
    public bool IsCurrent { get; set; }
}

public sealed class ListStylesResultDto
{
    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("current_text_style")]
    public string? CurrentTextStyle { get; set; }

    [JsonPropertyName("current_dim_style")]
    public string? CurrentDimStyle { get; set; }

    [JsonPropertyName("current_table_style")]
    public string? CurrentTableStyle { get; set; }

    [JsonPropertyName("current_linetype")]
    public string? CurrentLinetype { get; set; }

    [JsonPropertyName("text_styles")]
    public List<TextStyleInfoDto> TextStyles { get; set; } = new();

    [JsonPropertyName("dim_styles")]
    public List<DimStyleInfoDto> DimStyles { get; set; } = new();

    [JsonPropertyName("table_styles")]
    public List<TableStyleInfoDto> TableStyles { get; set; } = new();

    [JsonPropertyName("linetypes")]
    public List<LinetypeInfoDto> Linetypes { get; set; } = new();
}

public sealed class HandleLineageMappingDto
{
    [JsonPropertyName("source_handle")]
    public string SourceHandle { get; set; } = string.Empty;

    [JsonPropertyName("new_handles")]
    public List<string> NewHandles { get; set; } = new();

    [JsonPropertyName("operation")]
    public string Operation { get; set; } = string.Empty;

    [JsonPropertyName("kts_id_reminted")]
    public bool KtsIdReminted { get; set; }
}

public sealed class SaveDrawingResultDto
{
    [JsonPropertyName("saved_path")]
    public string SavedPath { get; set; } = string.Empty;

    [JsonPropertyName("dwg_version")]
    public string DwgVersion { get; set; } = string.Empty;

    [JsonPropertyName("size_bytes")]
    public long SizeBytes { get; set; }

    [JsonPropertyName("saved_as_copy")]
    public bool SavedAsCopy { get; set; }

    [JsonPropertyName("drawing_token_after")]
    public string DrawingTokenAfter { get; set; } = string.Empty;
}

public sealed class LayerInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("color_index")]
    public int ColorIndex { get; set; }

    [JsonPropertyName("linetype")]
    public string Linetype { get; set; } = "Continuous";

    [JsonPropertyName("lineweight")]
    public int Lineweight { get; set; }

    [JsonPropertyName("is_off")]
    public bool IsOff { get; set; }

    [JsonPropertyName("is_frozen")]
    public bool IsFrozen { get; set; }

    [JsonPropertyName("is_locked")]
    public bool IsLocked { get; set; }

    [JsonPropertyName("is_plottable")]
    public bool IsPlottable { get; set; }

    [JsonPropertyName("is_xref_dependent")]
    public bool IsXrefDependent { get; set; }

    [JsonPropertyName("entity_count")]
    public ulong EntityCount { get; set; }
}

public sealed class BlockInfoDto
{
    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("is_anonymous")]
    public bool IsAnonymous { get; set; }

    [JsonPropertyName("is_layout")]
    public bool IsLayout { get; set; }

    [JsonPropertyName("is_from_xref")]
    public bool IsFromXref { get; set; }

    [JsonPropertyName("is_overlay_xref")]
    public bool IsOverlayXref { get; set; }

    [JsonPropertyName("is_dynamic")]
    public bool IsDynamic { get; set; }

    [JsonPropertyName("description")]
    public string? Description { get; set; }

    [JsonPropertyName("entity_count")]
    public ulong EntityCount { get; set; }

    [JsonPropertyName("reference_count")]
    public ulong ReferenceCount { get; set; }

    [JsonPropertyName("model_space_reference_count")]
    public ulong ModelSpaceReferenceCount { get; set; }

    [JsonPropertyName("layout_reference_count")]
    public ulong LayoutReferenceCount { get; set; }

    [JsonPropertyName("nested_reference_count")]
    public ulong NestedReferenceCount { get; set; }

    [JsonPropertyName("total_affected_reference_count")]
    public ulong TotalAffectedReferenceCount { get; set; }

    [JsonPropertyName("locked_layer_reference_handles")]
    public List<string> LockedLayerReferenceHandles { get; set; } = new();

    [JsonPropertyName("attribute_tags")]
    public List<string> AttributeTags { get; set; } = new();

    [JsonPropertyName("nested_block_names")]
    public List<string> NestedBlockNames { get; set; } = new();
}

public sealed class DrawingInfoDto
{
    [JsonPropertyName("drawing_id")]
    public string DrawingId { get; set; } = string.Empty;

    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("name")]
    public string Name { get; set; } = string.Empty;

    [JsonPropertyName("path")]
    public string? Path { get; set; }

    [JsonPropertyName("is_active")]
    public bool IsActive { get; set; }

    [JsonPropertyName("is_read_only")]
    public bool IsReadOnly { get; set; }

    [JsonPropertyName("is_modified")]
    public bool IsModified { get; set; }

    [JsonPropertyName("units")]
    public string Units { get; set; } = "millimeters";

    [JsonPropertyName("active_space")]
    public string ActiveSpace { get; set; } = "model_space";

    [JsonPropertyName("model_space_entity_count")]
    public ulong ModelSpaceEntityCount { get; set; }

    [JsonPropertyName("layer_count")]
    public ulong LayerCount { get; set; }

    [JsonPropertyName("block_count")]
    public ulong BlockCount { get; set; }

    [JsonPropertyName("extents")]
    public BoundingBox3DDto? Extents { get; set; }

    [JsonPropertyName("ucs")]
    public CoordinateSystemDto Ucs { get; set; } = new();

    [JsonPropertyName("revision")]
    public ulong Revision { get; set; }

    [JsonPropertyName("fingerprint_guid")]
    public string? FingerprintGuid { get; set; }

    [JsonPropertyName("version_guid")]
    public string? VersionGuid { get; set; }

    [JsonPropertyName("undo_recording_enabled")]
    public bool UndoRecordingEnabled { get; set; }
}

public sealed class ExecuteBatchParamsDto
{
    [JsonPropertyName("execution_id")]
    public string ExecutionId { get; set; } = string.Empty;

    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("operations")]
    public List<JsonElement> Operations { get; set; } = new();

    [JsonPropertyName("idempotency_key")]
    public string? IdempotencyKey { get; set; }

    [JsonPropertyName("content_hash")]
    public string? ContentHash { get; set; }
}

public sealed class ExecuteBatchResultDto
{
    [JsonPropertyName("execution_id")]
    public string ExecutionId { get; set; } = string.Empty;

    [JsonPropertyName("drawing_token_before")]
    public string DrawingTokenBefore { get; set; } = string.Empty;

    [JsonPropertyName("drawing_token_after")]
    public string DrawingTokenAfter { get; set; } = string.Empty;

    [JsonPropertyName("created_handles")]
    public List<string> CreatedHandles { get; set; } = new();

    [JsonPropertyName("modified_handles")]
    public List<string> ModifiedHandles { get; set; } = new();

    [JsonPropertyName("deleted_handles")]
    public List<string> DeletedHandles { get; set; } = new();

    [JsonPropertyName("created_layers")]
    public List<string> CreatedLayers { get; set; } = new();

    [JsonPropertyName("modified_layers")]
    public List<string> ModifiedLayers { get; set; } = new();

    [JsonPropertyName("removed_layers")]
    public List<string> RemovedLayers { get; set; } = new();

    [JsonPropertyName("created_blocks")]
    public List<string> CreatedBlocks { get; set; } = new();

    [JsonPropertyName("modified_blocks")]
    public List<string> ModifiedBlocks { get; set; } = new();

    [JsonPropertyName("handle_mappings")]
    public List<HandleLineageMappingDto> HandleMappings { get; set; } = new();

    [JsonPropertyName("transaction_committed")]
    public bool TransactionCommitted { get; set; }

    [JsonPropertyName("rollback_available")]
    public bool RollbackAvailable { get; set; }

    [JsonPropertyName("idempotency_key")]
    public string? IdempotencyKey { get; set; }

    [JsonPropertyName("content_hash")]
    public string? ContentHash { get; set; }

    [JsonPropertyName("idempotent_replay")]
    public bool IdempotentReplay { get; set; }

    [JsonPropertyName("committed_in_cad_session")]
    public bool CommittedInCadSession { get; set; }

    [JsonPropertyName("persisted_to_disk")]
    public bool PersistedToDisk { get; set; }

    [JsonPropertyName("warnings")]
    public List<string> Warnings { get; set; } = new();
}

public sealed class GetExecutionReceiptParamsDto
{
    [JsonPropertyName("idempotency_key")]
    public string? IdempotencyKey { get; set; }

    [JsonPropertyName("execution_id")]
    public string? ExecutionId { get; set; }

    [JsonPropertyName("content_hash")]
    public string? ContentHash { get; set; }

    [JsonPropertyName("drawing_id")]
    public string? DrawingId { get; set; }
}

public sealed class ExecutionReceiptLookupResultDto
{
    [JsonPropertyName("found")]
    public bool Found { get; set; }

    [JsonPropertyName("in_flight")]
    public bool InFlight { get; set; }

    [JsonPropertyName("rolled_back")]
    public bool RolledBack { get; set; }

    [JsonPropertyName("source")]
    public string? Source { get; set; }

    [JsonPropertyName("current_drawing_id")]
    public string? CurrentDrawingId { get; set; }

    [JsonPropertyName("current_drawing_token")]
    public string? CurrentDrawingToken { get; set; }

    [JsonPropertyName("committed_in_cad_session")]
    public bool CommittedInCadSession { get; set; }

    [JsonPropertyName("persisted_to_disk")]
    public bool PersistedToDisk { get; set; }

    [JsonPropertyName("content_hash_matched")]
    public bool? ContentHashMatched { get; set; }

    [JsonPropertyName("batch_result")]
    public ExecuteBatchResultDto? BatchResult { get; set; }

    [JsonPropertyName("notes")]
    public string? Notes { get; set; }
}

public sealed class RollbackParamsDto
{
    [JsonPropertyName("execution_id")]
    public string ExecutionId { get; set; } = string.Empty;

    [JsonPropertyName("drawing_token")]
    public string? DrawingToken { get; set; }

    [JsonPropertyName("force")]
    public bool Force { get; set; }
}

public sealed class RollbackResultDto
{
    [JsonPropertyName("execution_id")]
    public string ExecutionId { get; set; } = string.Empty;

    [JsonPropertyName("rolled_back")]
    public bool RolledBack { get; set; }

    [JsonPropertyName("erased_created_handles")]
    public List<string> ErasedCreatedHandles { get; set; } = new();

    [JsonPropertyName("restored_modified_handles")]
    public List<string> RestoredModifiedHandles { get; set; } = new();

    [JsonPropertyName("restored_deleted_handles")]
    public List<string> RestoredDeletedHandles { get; set; } = new();

    [JsonPropertyName("restored_layers")]
    public List<string> RestoredLayers { get; set; } = new();

    [JsonPropertyName("removed_created_layers")]
    public List<string> RemovedCreatedLayers { get; set; } = new();

    [JsonPropertyName("restored_blocks")]
    public List<string> RestoredBlocks { get; set; } = new();

    [JsonPropertyName("removed_created_blocks")]
    public List<string> RemovedCreatedBlocks { get; set; } = new();

    [JsonPropertyName("conflicts_overridden")]
    public List<string> ConflictsOverridden { get; set; } = new();

    [JsonPropertyName("drawing_token_after")]
    public string DrawingTokenAfter { get; set; } = string.Empty;

    [JsonPropertyName("verified")]
    public bool Verified { get; set; }
}

public sealed class AssignedPersistentIdDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("kts_object_id")]
    public string KtsObjectId { get; set; } = string.Empty;

    [JsonPropertyName("persistent_id")]
    public string PersistentId { get; set; } = string.Empty;

    [JsonPropertyName("newly_assigned")]
    public bool NewlyAssigned { get; set; }

    [JsonPropertyName("reminted_from_duplicate")]
    public bool RemintedFromDuplicate { get; set; }

    [JsonPropertyName("parent_kts_id")]
    public string? ParentKtsId { get; set; }
}

public sealed class DuplicateKtsIdGroupDto
{
    [JsonPropertyName("kts_object_id")]
    public string KtsObjectId { get; set; } = string.Empty;

    [JsonPropertyName("preserved_handle")]
    public string PreservedHandle { get; set; } = string.Empty;

    [JsonPropertyName("duplicate_handles")]
    public List<string> DuplicateHandles { get; set; } = new();
}

public sealed class AssignPersistentIdsResultDto
{
    [JsonPropertyName("drawing_token_after")]
    public string DrawingTokenAfter { get; set; } = string.Empty;

    [JsonPropertyName("assignments")]
    public List<AssignedPersistentIdDto> Assignments { get; set; } = new();

    [JsonPropertyName("duplicate_groups_found")]
    public List<DuplicateKtsIdGroupDto> DuplicateGroupsFound { get; set; } = new();

    [JsonPropertyName("reminted_count")]
    public int RemintedCount { get; set; }
}

public sealed class CaptureViewResultDto
{
    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("output_path")]
    public string OutputPath { get; set; } = string.Empty;

    [JsonPropertyName("layout_name")]
    public string LayoutName { get; set; } = string.Empty;

    [JsonPropertyName("width_px")]
    public int WidthPx { get; set; }

    [JsonPropertyName("height_px")]
    public int HeightPx { get; set; }

    [JsonPropertyName("size_bytes")]
    public long SizeBytes { get; set; }

    [JsonPropertyName("capture_method")]
    public string CaptureMethod { get; set; } = "autocad_plot_png";

    [JsonPropertyName("window")]
    public BoundingBox3DDto? Window { get; set; }
}

public sealed class MeasureTableLayoutResultDto
{
    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("position")]
    public Point3DDto Position { get; set; } = new();

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto Bounds { get; set; } = new();

    [JsonPropertyName("width")]
    public double Width { get; set; }

    [JsonPropertyName("height")]
    public double Height { get; set; }

    [JsonPropertyName("num_rows")]
    public int NumRows { get; set; }

    [JsonPropertyName("num_columns")]
    public int NumColumns { get; set; }

    [JsonPropertyName("table_style")]
    public string TableStyle { get; set; } = string.Empty;

    [JsonPropertyName("units")]
    public string Units { get; set; } = "millimeters";
}

public sealed class PlacementObstacleDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("entity_type")]
    public string EntityType { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = string.Empty;

    [JsonPropertyName("block_name")]
    public string? BlockName { get; set; }

    [JsonPropertyName("from_expanded_enclosing_block")]
    public bool FromExpandedEnclosingBlock { get; set; }

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto Bounds { get; set; } = new();
}

public sealed class UnmeasurableEntityDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("entity_type")]
    public string EntityType { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = string.Empty;

    [JsonPropertyName("block_name")]
    public string? BlockName { get; set; }

    [JsonPropertyName("reason")]
    public string Reason { get; set; } = string.Empty;

    [JsonPropertyName("potentially_affects_zone")]
    public bool PotentiallyAffectsZone { get; set; } = true;
}

public sealed class ScanPlacementObstaclesResultDto
{
    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("owner_space")]
    public string OwnerSpace { get; set; } = "model_space";

    [JsonPropertyName("units")]
    public string Units { get; set; } = "millimeters";

    [JsonPropertyName("complete")]
    public bool Complete { get; set; }

    [JsonPropertyName("total_scanned_entities")]
    public int TotalScannedEntities { get; set; }

    [JsonPropertyName("unmeasurable_entity_count")]
    public int UnmeasurableEntityCount { get; set; }

    [JsonPropertyName("unmeasurable_entities")]
    public List<UnmeasurableEntityDto> UnmeasurableEntities { get; set; } = new();

    [JsonPropertyName("expanded_enclosing_blocks")]
    public List<string> ExpandedEnclosingBlocks { get; set; } = new();

    [JsonPropertyName("obstacles")]
    public List<PlacementObstacleDto> Obstacles { get; set; } = new();

    [JsonPropertyName("warnings")]
    public List<string> Warnings { get; set; } = new();
}

public sealed class DossierTextItemDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("text")]
    public string Text { get; set; } = string.Empty;

    [JsonPropertyName("position")]
    public Point3DDto Position { get; set; } = new();

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }

    [JsonPropertyName("height")]
    public double Height { get; set; }

    [JsonPropertyName("source_kind")]
    public string SourceKind { get; set; } = "text";

    [JsonPropertyName("parent_block_handle")]
    public string? ParentBlockHandle { get; set; }

    [JsonPropertyName("parent_block_name")]
    public string? ParentBlockName { get; set; }
}

public sealed class DossierTableItemDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }

    [JsonPropertyName("cells")]
    public List<List<string>> Cells { get; set; } = new();
}

public sealed class DossierDimItemDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }

    [JsonPropertyName("measurement")]
    public double Measurement { get; set; }

    [JsonPropertyName("text_override")]
    public string? TextOverride { get; set; }
}

public sealed class DossierBlockItemDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("block_name")]
    public string BlockName { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }

    [JsonPropertyName("child_layers")]
    public List<string> ChildLayers { get; set; } = new();

    [JsonPropertyName("attributes")]
    public Dictionary<string, string> Attributes { get; set; } = new();
}

public sealed class DossierFrameCandidateDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("block_name")]
    public string? BlockName { get; set; }

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto Bounds { get; set; } = new();
}

public sealed class DossierHatchItemDto
{
    [JsonPropertyName("handle")]
    public string Handle { get; set; } = string.Empty;

    [JsonPropertyName("layer")]
    public string Layer { get; set; } = "0";

    [JsonPropertyName("pattern_name")]
    public string PatternName { get; set; } = string.Empty;

    [JsonPropertyName("area")]
    public double Area { get; set; }

    [JsonPropertyName("bounds")]
    public BoundingBox3DDto? Bounds { get; set; }
}

public sealed class DossierDrawingScanDto
{
    [JsonPropertyName("drawing_name")]
    public string DrawingName { get; set; } = string.Empty;

    [JsonPropertyName("drawing_id")]
    public string DrawingId { get; set; } = string.Empty;

    [JsonPropertyName("units")]
    public string Units { get; set; } = "millimeters";

    [JsonPropertyName("is_active_drawing")]
    public bool IsActiveDrawing { get; set; }

    [JsonPropertyName("entity_count")]
    public int EntityCount { get; set; }

    [JsonPropertyName("texts")]
    public List<DossierTextItemDto> Texts { get; set; } = new();

    [JsonPropertyName("tables")]
    public List<DossierTableItemDto> Tables { get; set; } = new();

    [JsonPropertyName("dimensions")]
    public List<DossierDimItemDto> Dimensions { get; set; } = new();

    [JsonPropertyName("blocks")]
    public List<DossierBlockItemDto> Blocks { get; set; } = new();

    [JsonPropertyName("hatches")]
    public List<DossierHatchItemDto> Hatches { get; set; } = new();

    [JsonPropertyName("frame_candidates")]
    public List<DossierFrameCandidateDto> FrameCandidates { get; set; } = new();

    [JsonPropertyName("warnings")]
    public List<string> Warnings { get; set; } = new();
}

public sealed class ScanDossierSheetsResultDto
{
    [JsonPropertyName("drawing_token")]
    public string DrawingToken { get; set; } = string.Empty;

    [JsonPropertyName("drawings")]
    public List<DossierDrawingScanDto> Drawings { get; set; } = new();

    [JsonPropertyName("warnings")]
    public List<string> Warnings { get; set; } = new();
}
