// An origin plane: the square from -1 to 1 in its frame, translucent, with
// an outline inside its edge of constant pixel width. Outlines and fills are
// drawn apart, so where planes overlap only the nearest one's fill shows.
import body;

// Matches `PlanePush` in `src/render/planes.rs`.
struct PlanePush
{
    float4x4 clipFromLocal;
    // `SELECTED` and `HOVERED` bits.
    uint state;
    // The outline's width, physical pixels.
    float outline;
    // Scales the depth: below 1 for the depth pass, so the fill drawn after
    // it passes only where its plane is the nearest.
    float depthScale;
};

[[vk::push_constant]]
ConstantBuffer<PlanePush> push;

static const float3 COLOR = float3(0.55, 0.62, 0.75);
static const float FILL_ALPHA = 0.05;
static const float OUTLINE_ALPHA = 0.45;
static const float HIGHLIGHT_FILL_ALPHA = 0.16;
static const float HIGHLIGHT_OUTLINE_ALPHA = 1.0;

static const uint CORNERS[6] = { 0, 1, 2, 2, 1, 3 };

struct VSOutput
{
    float4 position : SV_Position;
    float2 local : LOCAL;
};

[shader("vertex")]
VSOutput vsmain(uint id : SV_VulkanVertexID)
{
    uint corner = CORNERS[id];
    float2 local = float2(corner & 1, corner >> 1) * 2.0 - 1.0;
    VSOutput output;
    output.position = mul(push.clipFromLocal, float4(local, 0.0, 1.0));
    output.position.z *= push.depthScale;
    output.local = local;
    return output;
}

float3 color()
{
    return push.state != 0 ? highlightColor(push.state) : COLOR;
}

// The outline alone.
[shader("fragment")]
float4 fsoutline(VSOutput input) : SV_Target
{
    // Pixels to the nearer edge.
    float2 inside = (1.0 - abs(input.local)) / fwidth(input.local);
    float edge = saturate(push.outline + 0.5 - min(inside.x, inside.y));
    float alpha = push.state != 0 ? HIGHLIGHT_OUTLINE_ALPHA : OUTLINE_ALPHA;
    return float4(color(), alpha * edge);
}

// The fill alone; the depth pass runs it too, writing no colour.
[shader("fragment")]
float4 fsfill(VSOutput input) : SV_Target
{
    return float4(color(), push.state != 0 ? HIGHLIGHT_FILL_ALPHA : FILL_ALPHA);
}
