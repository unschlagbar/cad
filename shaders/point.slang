// Vertices as round dots of a constant pixel size.
import body;

[[vk::push_constant]]
ConstantBuffer<Push> push;

// Matches `PointVertex` in `src/render/bodies.rs`.
struct VSInput
{
    [[vk::location(0)]]
    float3 position : POSITION;
    // A corner of the dot's square, each coordinate -1 or 1.
    [[vk::location(1)]]
    float2 corner : CORNER;
    [[vk::location(2)]]
    uint vertex : VERTEX;
};

struct VSOutput
{
    float4 position : SV_Position;
    float2 corner : CORNER;
    nointerpolation uint2 id : PICK_ID;
    nointerpolation uint state : STATE;
};

VSOutput vertex(VSInput input, Body body, uint instance)
{
    VSOutput output;
    float4 clip = mul(push.projection, body.toView(input.position));
    float2 offset = input.corner * push.pointSize * 0.5;
    output.position = pullToEye(offsetPixels(clip, offset, push.viewport), 2e-3 + push.pull, push.depthUnit);
    output.corner = input.corner;
    output.state = stateOf(body, push);
    output.id = pickId(instance, PICK_VERTEX, input.vertex);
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
    float2 corner : CORNER;
    nointerpolation uint2 id : PICK_ID;
};

[shader("vertex")]
PickOutput vspick(VSInput input, [[vk::location(5)]] Body body, uint instance : SV_VulkanInstanceID)
{
    VSOutput full = vertex(input, body, instance);
    PickOutput output;
    output.position = full.position;
    output.corner = full.corner;
    output.id = full.id;
    return output;
}

[shader("fragment")]
float4 fsmain(VSOutput input) : SV_Target
{
    if (length(input.corner) > 1.0)
        discard;
    return lineColor(input.state);
}

[shader("fragment")]
uint4 fspick(PickOutput input) : SV_Target
{
    if (length(input.corner) > 1.0)
        discard;
    return pickOutput(input.id, input.position.z);
}
