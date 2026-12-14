// An origin plane: the square from -1 to 1 in its frame, translucent, with
// an outline inside its edge of constant pixel width.
import body;

// Matches `PlanePush` in `src/render/planes.rs`.
struct PlanePush
{
    float4x4 clipFromLocal;
    // `SELECTED` and `HOVERED` bits.
    uint state;
    // The outline's width, physical pixels.
    float outline;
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
    output.local = local;
    return output;
}

[shader("fragment")]
float4 fsmain(VSOutput input) : SV_Target
{
    // Pixels to the nearer edge.
    float2 inside = (1.0 - abs(input.local)) / fwidth(input.local);
    float edge = saturate(push.outline + 0.5 - min(inside.x, inside.y));
    bool lit = push.state != 0;
    float3 color = lit ? highlightColor(push.state) : COLOR;
    float fill = lit ? HIGHLIGHT_FILL_ALPHA : FILL_ALPHA;
    float outline = lit ? HIGHLIGHT_OUTLINE_ALPHA : OUTLINE_ALPHA;
    return float4(color, lerp(fill, outline, edge));
}
