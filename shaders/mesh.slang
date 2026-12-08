// Matches `MeshPush` in `src/render/mesh.rs`: column-major, as `Mat4::to_f32` writes it.
struct Push
{
    float4x4 view;
    float4x4 projection;
};
[[vk::push_constant]]
ConstantBuffer<Push> push;

struct VSInput
{
    [[vk::location(0)]]
    float3 position : POSITION;
    [[vk::location(1)]]
    float3 normal : NORMAL;
};

struct VSOutput
{
    float4 position : SV_Position;
    float3 viewNormal : NORMAL;
};

static const float3 BASE = float3(0.62, 0.66, 0.72);

[shader("vertex")]
VSOutput vsmain(VSInput input)
{
    VSOutput output;
    output.viewNormal = mul((float3x3)push.view, input.normal);
    output.position = mul(push.projection, mul(push.view, float4(input.position, 1.0)));
    return output;
}

// Headlight: lit from the camera, so the face turned to the viewer is brightest.
[shader("fragment")]
float4 fsmain(VSOutput input) : SV_Target
{
    float light = max(normalize(input.viewNormal).z, 0.0);
    return float4(BASE * (0.25 + 0.75 * light), 1.0);
}
