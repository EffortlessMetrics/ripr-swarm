@testset "falling" begin
    @test falling(7, 3) == 7 * 6 * 5 * 4
    @test_throws DomainError falling(3, 7)
    @test_throws DomainError falling(3, -1)
    @test falling(5, 5) == 1

    @testset "BigInt" begin
        @test falling(big(7), big(3)) == 840
        @test_throws DomainError falling(big(3), big(7))
    end
end
