// The grid on its plane, Z = 0 of the grid's frame: one triangle over the
// viewport, and per pixel the point where its ray meets the plane, found
// through the inverse of the projection and the view (relative to the eye,
// in the grid's frame).

// Matches `GridPush` in `src/render/grid.rs`.
struct Push
{
    float4x4 eyeFromClip;
    // The eye in the grid's frame; w: millimetres per display unit.
    float4 eye;
    // The viewport's offset and size, physical pixels.
    float4 viewport;
    // From the eye, where the grid has faded out.
    float fade;
    // Half a line's width, physical pixels.
    float halfWidth;
    // The axes' colours; alpha 0 draws no axis.
    uint xColor;
    uint yColor;
    // Where no axis is drawn: lower and upper corner (an empty box: lower
    // past upper), grown by AXIS_GAP line widths.
    float4 noAxes;
};

[[vk::push_constant]]
ConstantBuffer<Push> push;

// The smallest cell a level of lines is drawn at, in pixels; ten times it,
// it is drawn in full.
static const float MIN_CELL = 8.0;
static const float3 LINE = float3(0.62, 0.61, 0.59);
static const float LINE_ALPHA = 0.32;
static const float AXIS_ALPHA = 0.9;
static const float AXIS_GAP = 12.0;
// How much nearer than the plane the grid's depth is, relative, so it wins
// over a face in the same plane.
static const float PULL = 1e-4;

struct VSOutput
{
    float4 position : SV_Position;
};

[shader("vertex")]
VSOutput vsmain(uint id : SV_VulkanVertexID)
{
    VSOutput output;
    float2 corner = float2((id << 1) & 2, id & 2);
    output.position = float4(corner * 2.0 - 1.0, 0.0, 1.0);
    return output;
}

struct FSOutput
{
    float4 color : SV_Target;
    float depth : SV_Depth;
};

float4 unpack(uint c)
{
    return float4((c >> uint4(0, 8, 16, 24)) & 0xff) / 255.0;
}

// How much of the pixel the lines every `spacing` cover, from the plane
// point `p` and its millimetres per pixel `perPixel` on each axis.
float lines(float2 p, float2 perPixel, float spacing)
{
    float2 off = abs(frac(p / spacing + 0.5) - 0.5) * spacing / perPixel;
    float2 cover = saturate(push.halfWidth + 0.5 - off);
    return max(cover.x, cover.y);
}

[shader("fragment")]
FSOutput fsmain(VSOutput input)
{
    float2 ndc = (input.position.xy - push.viewport.xy) / push.viewport.zw * 2.0 - 1.0;
    // The pixel's ray, homogeneous and linear in the depth: `far` at depth 0
    // (infinitely far in perspective) plus `perDepth` per unit of depth.
    // Solved for the depth where it meets the plane, not mixed from two
    // points near the eye, which loses the f32 precision far from it.
    float4 far = mul(push.eyeFromClip, float4(ndc, 0.0, 1.0));
    float4 perDepth = mul(push.eyeFromClip, float4(0.0, 0.0, 1.0, 0.0));
    float depth = -(far.z + push.eye.z * far.w) / (perDepth.z + push.eye.z * perDepth.w);
    float4 h = far + perDepth * depth;
    float3 fromEye = h.xyz / h.w;
    float2 p = fromEye.xy + push.eye.xy;

    float2 perPixel = max(fwidth(p), 1e-12);
    float unit = push.eye.w;
    float lod = log10(MIN_CELL * max(perPixel.x, perPixel.y) / unit);
    float level = ceil(lod);
    float minor = unit * pow(10.0, level);
    float grid = max(lines(p, perPixel, minor) * (level - lod), lines(p, perPixel, minor * 10.0));

    float fade = 1.0 - smoothstep(push.fade * 0.25, push.fade, length(fromEye));
    float4 color = float4(LINE, grid * LINE_ALPHA * fade);
    float2 axis = saturate(push.halfWidth + 0.5 - abs(p.yx) / perPixel.yx);
    float2 gap = AXIS_GAP * 2.0 * push.halfWidth * perPixel;
    if (all(p >= push.noAxes.xy - gap) && all(p <= push.noAxes.zw + gap))
        axis = 0.0;
    float4 x = unpack(push.xColor);
    float4 y = unpack(push.yColor);
    color = lerp(color, float4(x.rgb, AXIS_ALPHA * fade), axis.x * x.a);
    color = lerp(color, float4(y.rgb, AXIS_ALPHA * fade), axis.y * y.a);

    // Behind the near plane, or beyond infinity: above the horizon. Tested
    // last, so the derivatives above see every pixel of a quad.
    if (!(depth > 0.0 && depth <= 1.0))
        discard;
    FSOutput output;
    output.color = color;
    output.depth = min(depth * (1.0 + PULL), 1.0);
    return output;
}
