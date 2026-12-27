@testset "logrisk" begin
    @test isnan(SmallNumerics.logrisk(-100))
    for T in (Float32, Float64)
        y = logrisk(T(0.5))
        @test y isa T
        @test isfinite(y)
    end
end

@testset "generated" begin
    @test isnan(SmallNumerics.safe_asin(2.0))
    @test SmallNumerics.safe_acos(0.5) == acos(0.5)
end

@testset "center" begin
    c = center([1.0, 2.0, 6.0])
    @test length(c) == 3
    @test all(isfinite, c)
end

@testset "half_open" begin
    @test half_open(0.5)
    @test half_open(0)
    @test !half_open(1)
end

@testset "spread" begin
    @test spread(3, 5) == 2
end
