// What the body pipelines share: the push constants, one body's placement
// and the pick ids. Each pipeline's file has `vsmain` and `fsmain` for the
// scene pass, and `vspick` and `fspick` for the pick pass, which writes only
// what `fspick` reads.
module body;

// Matches `ScenePush` in `src/render/bodies.rs`.
public struct Push
{
    public float4x4 projection;
    // Physical pixels.
    public float2 viewport;
    public float edgeWidth;
    public float pointSize;
    // The highlight state of what the draw shows, over its bodies' own.
    public uint highlight;
    // Added to the pull toward the eye, so a highlight lies over what it marks.
    public float pull;
    // Clip depth per unit of pull: the projection's (`OrbitCamera::depth_unit`).
    public float depthUnit;
};

// Matches `Instance` in `src/render/bodies.rs`: the model-view transform,
// relative to the eye, its inverse transpose for normals, and the body's
// highlight state. An entry point takes it at `[[vk::location(5)]]`; the
// fields follow on from there.
public struct Body
{
    public float3 axisX : BODY_X;
    public float3 axisY : BODY_Y;
    public float3 axisZ : BODY_Z;
    public float3 origin : BODY_ORIGIN;
    public float3 normalX : BODY_NX;
    public float3 normalY : BODY_NY;
    public float3 normalZ : BODY_NZ;
    public uint state : BODY_STATE;

    public float4 toView(float3 p)
    {
        return float4(axisX * p.x + axisY * p.y + axisZ * p.z + origin, 1.0);
    }

    public float3 normalToView(float3 n)
    {
        return normalX * n.x + normalY * n.y + normalZ * n.z;
    }
};

// Moves a clip position by `offset` physical pixels on screen.
public float4 offsetPixels(float4 clip, float2 offset, float2 viewport)
{
    clip.xy += offset * 2.0 / viewport * clip.w;
    return clip;
}

// Pulls a clip position toward the eye by a fraction of its distance, so
// lines on a face win the depth test against it. Reverse Z: nearer is greater.
public float4 pullToEye(float4 clip, float fraction, float depthUnit)
{
    clip.z += fraction * depthUnit;
    return clip;
}

public static const float3 LINE_COLOR = float3(0.13, 0.127, 0.123);

// Highlight states, matching `SELECTED` and `HOVERED` in `src/render/bodies.rs`.
public static const uint SELECTED = 1;
public static const uint HOVERED = 2;
static const float3 SELECTED_COLOR = float3(1.0, 0.55, 0.12);
static const float3 HOVERED_COLOR = float3(1.0, 0.86, 0.55);
// How much of the highlight colour a face takes.
static const float FACE_TINT = 0.35;

// The state a draw shows a body's part in.
public uint stateOf(Body body, Push push)
{
    return body.state | push.highlight;
}

public float3 highlightColor(uint state)
{
    return (state & HOVERED) != 0 ? HOVERED_COLOR : SELECTED_COLOR;
}

// Lines and dots take the highlight's colour.
public float4 lineColor(uint state)
{
    return float4(state == 0 ? LINE_COLOR : highlightColor(state), 1.0);
}

// Faces are tinted with it.
public float4 faceColor(float3 shaded, uint state)
{
    return float4(state == 0 ? shaded : lerp(shaded, highlightColor(state), FACE_TINT), 1.0);
}

// Matches `PickKind` in `src/render/pick.rs`.
public static const uint PICK_FACE = 1;
public static const uint PICK_EDGE = 2;
public static const uint PICK_VERTEX = 3;

// What the pick pass writes: the instance plus one (0 is nothing), and the
// element's kind in the top two bits over its index.
public uint2 pickId(uint instance, uint kind, uint element)
{
    return uint2(instance + 1, kind << 30 | element);
}

// The pick pass's pixel: the id, then the depth as bits, because only faces
// write the depth buffer.
public uint4 pickOutput(uint2 id, float depth)
{
    return uint4(id, asuint(depth), 0);
}
