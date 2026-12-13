import body;

[[vk::push_constant]]
ConstantBuffer<Push> push;

// Matches `MeshVertex` in `src/render/bodies.rs`.
struct VSInput
{
    [[vk::location(0)]]
    float3 position : POSITION;
    [[vk::location(1)]]
    float3 normal : NORMAL;
    [[vk::location(2)]]
    uint face : FACE;
};

struct VSOutput
{
    float4 position : SV_Position;
    float3 viewNormal : NORMAL;
    nointerpolation uint2 id : PICK_ID;
    nointerpolation uint state : STATE;
};

static const float3 BASE = float3(0.74, 0.735, 0.72);

VSOutput vertex(VSInput input, Body body, uint instance)
{
    VSOutput output;
    output.viewNormal = body.normalToView(input.normal);
    float4 clip = mul(push.projection, body.toView(input.position));
    output.position = pullToEye(clip, push.pull, push.depthUnit);
    output.state = stateOf(body, push);
    output.id = pickId(instance, PICK_FACE, input.face);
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
    nointerpolation uint2 id : PICK_ID;
};

[shader("vertex")]
PickOutput vspick(VSInput input, [[vk::location(5)]] Body body, uint instance : SV_VulkanInstanceID)
{
    VSOutput full = vertex(input, body, instance);
    PickOutput output;
    output.position = full.position;
    output.id = full.id;
    return output;
}

// Headlight: lit from the camera, so the face turned to the viewer is brightest.
[shader("fragment")]
float4 fsmain(VSOutput input) : SV_Target
{
    float light = max(normalize(input.viewNormal).z, 0.0);
    return faceColor(BASE * (0.25 + 0.75 * light), input.state);
}

[shader("fragment")]
uint4 fspick(PickOutput input) : SV_Target
{
    return pickOutput(input.id, input.position.z);
}
