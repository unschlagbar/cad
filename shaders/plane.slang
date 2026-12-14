// The origin planes, all three in one draw of 18 vertices: each the square
// from -1 to 1 in its frame, translucent, with an outline inside its edge
// of constant pixel width. A plane the draw leaves out is a triangle without
// area. Where planes overlap only the nearest fill of those not lit shows.
import body;

// Matches `PlanePush` in `src/render/planes.rs`: 128 bytes, the push
// constants every device has.
struct PlanePush
{
    // The planes' common centre in clip space.
    float4 origin;
    // Per plane, its local X and Y axes times its half side, in clip space.
    float4 axes[6];
    // The outline's width, physical pixels.
    float outline;
    // Scales the depth: below 1 for the depth pass, so the fill drawn after
    // it passes only where its plane is the nearest.
    float depthScale;
    // Per plane, 8 bits of `SELECTED` and `HOVERED`.
    uint states;
    // The planes this draw covers, one bit each.
    uint drawn;
};

[[vk::push_constant]]
ConstantBuffer<PlanePush> push;

static const float3 COLOR = float3(0.55, 0.62, 0.75);
static const float FILL_ALPHA = 0.05;
static const float OUTLINE_ALPHA = 0.45;
static const float HIGHLIGHT_FILL_ALPHA = 0.16;
static const float HIGHLIGHT_OUTLINE_ALPHA = 1.0;

// The corners of a square's two triangles, 0 to 3, two bits each.
static const uint CORNERS = 0xDA4;

struct VSOutput
{
    float4 position : SV_Position;
    float2 local : LOCAL;
    nointerpolation uint state : STATE;
};

// `push.axes[i]` without indexing by a value computed in the shader (a
// loop is turned back into that): with it, Intel's Windows driver draws the
// last plane wrong in orthographic projection.
float4 axis(uint i)
{
    return i == 0 ? push.axes[0]
        : i == 1 ? push.axes[1]
        : i == 2 ? push.axes[2]
        : i == 3 ? push.axes[3]
        : i == 4 ? push.axes[4]
        : push.axes[5];
}

[shader("vertex")]
VSOutput vsmain(uint id : SV_VulkanVertexID)
{
    uint plane = id / 6;
    uint corner = CORNERS >> (2 * (id % 6)) & 3;
    float2 local = float2(corner & 1, corner >> 1) * 2.0 - 1.0;
    VSOutput output;
    output.position = push.origin + axis(2 * plane) * local.x + axis(2 * plane + 1) * local.y;
    output.position.z *= push.depthScale;
    if ((push.drawn >> plane & 1) == 0)
        output.position = float4(0.0, 0.0, 0.0, 1.0);
    output.local = local;
    output.state = push.states >> (8 * plane) & 0xff;
    return output;
}

float3 color(uint state)
{
    return state != 0 ? highlightColor(state) : COLOR;
}

// The outline, and for a lit plane its fill too.
[shader("fragment")]
float4 fsoutline(VSOutput input) : SV_Target
{
    // Pixels to the nearer edge.
    float2 inside = (1.0 - abs(input.local)) / fwidth(input.local);
    float edge = saturate(push.outline + 0.5 - min(inside.x, inside.y));
    bool lit = input.state != 0;
    float fill = lit ? HIGHLIGHT_FILL_ALPHA : 0.0;
    float outline = lit ? HIGHLIGHT_OUTLINE_ALPHA : OUTLINE_ALPHA;
    return float4(color(input.state), lerp(fill, outline, edge));
}

// The fill; the depth pass runs it too, writing no colour.
[shader("fragment")]
float4 fsfill(VSOutput input) : SV_Target
{
    return float4(color(input.state), input.state != 0 ? HIGHLIGHT_FILL_ALPHA : FILL_ALPHA);
}
