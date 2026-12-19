// Non-RT fallback stubs for GPUs without DXR Tier 1.1 (e.g. GTX 10/16 series, RX 5000).
// Every ray query cleanly reports a miss (Proceed() == false, CommittedStatus() == COMMITTED_NOTHING)
// so lighting, GI, ambient, reflection, shadow, and auto-exposure compute passes still compile under
// plain SM 6.6 and run to completion without producing zeroed/black buffers or NaN exposure flashes.

#ifndef REMONO_NO_RT_STUB_HLSLI
#define REMONO_NO_RT_STUB_HLSLI

struct LarpNoRtAs
{
    uint _unused;
};

struct LarpZeroRwBab
{
    uint _unused;

    uint Load(uint byte_offset) { return 0u; }
    uint2 Load2(uint byte_offset) { return uint2(0u, 0u); }
    uint3 Load3(uint byte_offset) { return uint3(0u, 0u, 0u); }
    uint4 Load4(uint byte_offset) { return uint4(0u, 0u, 0u, 0u); }

    template<typename T>
    T Load(uint byte_offset) { return (T)0; }

    void Store(uint byte_offset, uint v) {}
    void Store2(uint byte_offset, uint2 v) {}
    void Store3(uint byte_offset, uint3 v) {}
    void Store4(uint byte_offset, uint4 v) {}

    void InterlockedAdd(uint byte_offset, uint v) {}
    void InterlockedAdd(uint byte_offset, uint v, out uint orig) { orig = 0u; }
    void InterlockedOr(uint byte_offset, uint v) {}
    void InterlockedOr(uint byte_offset, uint v, out uint orig) { orig = 0u; }
    void InterlockedMax(uint byte_offset, uint v) {}
    void InterlockedMin(uint byte_offset, uint v) {}
};

template<uint FLAGS>
struct LarpMissRayQuery
{
    float _tmin;
    float _tmax;
    float3 _origin;
    float3 _direction;

    void TraceRayInline(LarpNoRtAs accel, uint flags, uint mask, RayDesc ray)
    {
        _tmin = ray.TMin;
        _tmax = ray.TMax;
        _origin = ray.Origin;
        _direction = ray.Direction;
    }

    bool Proceed() { return false; }
    void Abort() {}
    void CommitNonOpaqueTriangleHit() {}

    uint CommittedStatus() { return COMMITTED_NOTHING; }
    uint CandidateType() { return 0u; }

    float CommittedRayT() { return _tmax; }
    uint CommittedInstanceID() { return 0u; }
    uint CommittedInstanceIndex() { return 0u; }
    uint CommittedInstanceContributionToHitGroupIndex() { return 0u; }
    uint CommittedGeometryIndex() { return 0u; }
    uint CommittedPrimitiveIndex() { return 0u; }
    float2 CommittedTriangleBarycentrics() { return float2(0.0f, 0.0f); }
    bool CommittedTriangleFrontFace() { return false; }
    float3x4 CommittedObjectToWorld3x4()
    {
        return float3x4(
            1.0f, 0.0f, 0.0f, 0.0f,
            0.0f, 1.0f, 0.0f, 0.0f,
            0.0f, 0.0f, 1.0f, 0.0f
        );
    }
    float3x4 CommittedWorldToObject3x4()
    {
        return float3x4(
            1.0f, 0.0f, 0.0f, 0.0f,
            0.0f, 1.0f, 0.0f, 0.0f,
            0.0f, 0.0f, 1.0f, 0.0f
        );
    }

    float CandidateRayT() { return 0.0f; }
    float CandidateTriangleRayT() { return 0.0f; }
    uint CandidateInstanceID() { return 0u; }
    uint CandidateInstanceIndex() { return 0u; }
    uint CandidateInstanceContributionToHitGroupIndex() { return 0u; }
    uint CandidateGeometryIndex() { return 0u; }
    uint CandidatePrimitiveIndex() { return 0u; }
    float2 CandidateTriangleBarycentrics() { return float2(0.0f, 0.0f); }
    bool CandidateTriangleFrontFace() { return false; }
    float3x4 CandidateObjectToWorld3x4()
    {
        return float3x4(
            1.0f, 0.0f, 0.0f, 0.0f,
            0.0f, 1.0f, 0.0f, 0.0f,
            0.0f, 0.0f, 1.0f, 0.0f
        );
    }
    float3x4 CandidateWorldToObject3x4()
    {
        return float3x4(
            1.0f, 0.0f, 0.0f, 0.0f,
            0.0f, 1.0f, 0.0f, 0.0f,
            0.0f, 0.0f, 1.0f, 0.0f
        );
    }
    uint RayFlags() { return FLAGS; }
    float3 WorldRayOrigin() { return _origin; }
    float3 WorldRayDirection() { return _direction; }
    float RayTMin() { return _tmin; }
};

#define RayQuery LarpMissRayQuery
#define RaytracingAccelerationStructure LarpNoRtAs

#endif
