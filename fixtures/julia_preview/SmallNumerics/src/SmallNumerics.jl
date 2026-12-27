"Small numeric routines for ripr's Julia preview evidence."
module SmallNumerics

export falling, logrisk, center, half_open, spread

"""
    falling(n, k)

`n * (n-1) * ... * (k+1)`.
"""
function falling(n::T, k::T) where {T<:Integer}
    if k < 0 || k > n
        throw(DomainError((n, k), "need 0 <= k <= n"))
    end
    f = one(T)
    while n > k
        f *= n
        n -= 1
    end
    return f
end

function falling(n::BigInt, k::BigInt)
    if k < 0 || k > n
        throw(DomainError((n, k), "need 0 <= k <= n"))
    end
    return prod(k+1:n; init=big(1))
end

falling(n::Integer, k::Integer) = falling(promote(n, k)...)

# NaN outside the domain, instead of a DomainError.
function logrisk(x::Real)
    xf = float(x)
    xf >= -1 ? log1p(xf) : oftype(xf, NaN)
end

# Generated: the method names exist only after the loop runs.
for f in (:asin, :acos)
    @eval $(Symbol(:safe_, f))(x::Real) = abs(x) <= 1 ? $f(x) : NaN
end

"Subtract the mean from every element."
function center(x::AbstractVector{<:Real})
    m = sum(x) / length(x)
    return x .- m
end

half_open(x::Real) = 0 <= x < 1

spread(x::Real, y::Real) = abs(x - y)

end
