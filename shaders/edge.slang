// Edges as screen-space quads of a constant pixel width with round caps: each
// segment end is drawn twice, once to each side.
import body;

[[vk::push_constant]]
ConstantBuffer<Push> push;

// Matches `EdgeVertex` in `src/render/bodies.rs`.
struct VSInput
{
    [[vk::location(0)]]
    float3 at : AT;
    [[vk::location(1)]]
    float3 other : OTHER;
    // +1 or -1: the side of the line, seen from `at` toward `other`.
    [[vk::location(2)]]
    float side : SIDE;
    // 0 at the segment's first point, 1 at its second.
    [[vk::location(3)]]
    float end : END;
    [[vk::location(4)]]
    uint edge : EDGE;
};

struct VSOutput
{
    float4 position : SV_Position;
    // Pixels from the segment's first point along it, and from the line across it.
    noperspective float2 cap : CAP;
    // The segment's length in pixels.
    nointerpolation float length : LENGTH;
    nointerpolation uint2 id : PICK_ID;
    nointerpolation uint state : STATE;
};

// Past its ends a segment reaches as far as a dot of the same width does, so
// a vertex dot covers the edge's end and wins it in the pick pass.
bool outsideCap(float2 cap, float length)
{
    float halfWidth = push.edgeWidth * 0.5;
    float past = max(-cap.x, cap.x - length);
    return past > 0.0 && past * past + cap.y * cap.y > halfWidth * halfWidth;
}

VSOutput vertex(VSInput input, Body body, uint instance)
{
    float4 at = mul(push.projection, body.toView(input.at));
    float4 other = mul(push.projection, body.toView(input.other));
    float2 halfViewport = push.viewport * 0.5;
    float2 along = other.xy / other.w * halfViewport - at.xy / at.w * halfViewport;
    float length = length(along);
    float2 dir = length > 0.0 ? along / length : float2(1.0, 0.0);
    float halfWidth = push.edgeWidth * 0.5;
    // Out past the end by half the width, so segments join without a gap.
    float2 offset = (float2(-dir.y, dir.x) * input.side - dir) * halfWidth;
    float4 position = offsetPixels(at, offset, push.viewport);
    // The step past the end continues the line's depth, which is linear on
    // screen. With the end's depth instead, the quad would tilt toward the
    // other end and fall behind the faces at the line itself.
    if (length > 0.0)
    {
        float depth = at.z / at.w;
        depth += (depth - other.z / other.w) * (halfWidth / length);
        position.z = depth * position.w;
    }
    VSOutput output;
    output.position = pullToEye(position, 1e-3 + push.pull, push.depthUnit);
    output.cap = float2(input.end * (length + 2.0 * halfWidth) - halfWidth, input.side * halfWidth);
    output.length = length;
    output.state = stateOf(body, push);
    output.id = pickId(instance, PICK_EDGE, input.edge);
    return output;
}

[shader("vertex")]
VSOutput vsmain(VSInput input, [[vk::location(5)]] Body body, uint instance : SV_VulkanInstanceID)
{
    return vertex(input, body, instance);
}

// What the pick pass reads.
struct PickOutput
{
    float4 position : SV_Position;
    noperspective float2 cap : CAP;
    nointerpolation float length : LENGTH;
    nointerpolation uint2 id : PICK_ID;
};

[shader("vertex")]
PickOutput vspick(VSInput input, [[vk::location(5)]] Body body, uint instance : SV_VulkanInstanceID)
{
    VSOutput full = vertex(input, body, instance);
    PickOutput output;
    output.position = full.position;
    output.cap = full.cap;
    output.length = full.length;
    output.id = full.id;
    return output;
}

[shader("fragment")]
float4 fsmain(VSOutput input) : SV_Target
{
    if (outsideCap(input.cap, input.length))
        discard;
    return lineColor(input.state);
}

[shader("fragment")]
uint4 fspick(PickOutput input) : SV_Target
{
    if (outsideCap(input.cap, input.length))
        discard;
    return pickOutput(input.id, input.position.z);
}
