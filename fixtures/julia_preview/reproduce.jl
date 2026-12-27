# Runs every case in cases.toml against real Julia and records the outcome.
#
#   julia reproduce.jl <ripr binary> <work directory> [case id ...]
#
# For each case: the untouched tests must pass; the edit is applied and the
# tests run again; when a test is given, it must pass on the original source
# and fail on the edited source. Then ripr reads the same edit, before and
# after the test is added, without running anything. Needs network access the
# first time, to fetch the pinned packages.
using TOML

const HERE = @__DIR__
const RIPR = abspath(ARGS[1])
const WORK = mkpath(abspath(ARGS[2]))
const SPEC = TOML.parsefile(joinpath(HERE, "cases.toml"))
const WANTED = ARGS[3:end]

quiet(cmd) = success(pipeline(ignorestatus(cmd); stdout=devnull, stderr=devnull))

function checkout(name)
    dir = joinpath(WORK, name)
    isdir(joinpath(dir, ".git")) && return dir
    info = SPEC["package"][name]
    if haskey(info, "path")
        cp(joinpath(HERE, info["path"]), dir; force=true)
        run(`git -C $dir init -q`)
    else
        run(`git clone -q $(info["url"]) $dir`)
        run(`git -C $dir checkout -q $(info["commit"])`)
        # The clone must not see upstream configuration of ripr.
        write(joinpath(dir, "ripr.toml"), "[languages]\nenabled = [\"julia\"]\n")
    end
    open(io -> println(io, "Manifest.toml"), joinpath(dir, ".git", "info", "exclude"), "a")
    run(`git -C $dir add -A`)
    run(`git -C $dir -c user.name=ripr -c user.email=ripr@example.invalid commit -q -m base`)
    return dir
end

julia(dir, code) = `$(Base.julia_cmd()) --startup-file=no --project=$dir -e $code`

"Time to resolve and precompile, kept apart from test time."
prepare(dir) = @elapsed quiet(julia(dir, "using Pkg; Pkg.instantiate(); Pkg.precompile()"))

"Runs the suite, or one assertion alone, in a fresh process."
function tests(dir; only=nothing)
    name = TOML.parsefile(joinpath(dir, "Project.toml"))["name"]
    ok = false
    seconds = @elapsed begin
        ok = if only === nothing
            quiet(julia(dir, "using Pkg; Pkg.test()"))
        else
            quiet(julia(dir, "using Test, $name; $only"))
        end
    end
    return (ok ? "pass" : "fail"), round(seconds; digits=1)
end

function edit(dir, case; undo=false)
    path = joinpath(dir, case["file"])
    lines = readlines(path; keep=true)
    from, to = undo ? (case["to"], case["from"]) : (case["from"], case["to"])
    before = lines[case["line"]]
    count(from, before) == 1 || error("$(case["id"]): `$from` must occur once in: $before")
    lines[case["line"]] = replace(before, from => to)
    write(path, join(lines))
end

field(text, key) = (m = match(Regex("\"$key\": \"([^\"]+)\""), text)) === nothing ? nothing : m[1]

"The class ripr gives the edited line, and how long ripr took."
function static(dir, case)
    out = ""
    seconds = @elapsed out = read(Cmd(`$RIPR check --json`; dir), String)
    line = case["line"]
    # The finding on the edited line whose expression holds the edit.
    for block in split(out, "\"classification\": ")[2:end]
        occursin("\"line\": $line,", block) || continue
        expression = something(field(block, "expression"), "")
        occursin(case["to"], expression) || continue
        return split(block, '"')[2], round(seconds; digits=2)
    end
    return "no finding", round(seconds; digits=2)
end

results = Dict{String,Any}[]
bad = String[]
prepared = Set{String}()
for case in SPEC["case"]
    isempty(WANTED) || case["id"] in WANTED || continue
    dir = checkout(case["package"])
    row = Dict{String,Any}("id" => case["id"], "package" => case["package"])
    if !(dir in prepared)
        row["prepare_seconds"] = round(prepare(dir); digits=1)
        push!(prepared, dir)
        first(tests(dir)) == "pass" || error("$dir: tests fail before any edit")
    end
    note(key, got, want) = (row[key] = got; got == want || push!(bad, "$(case["id"]) $key: $got, expected $want"))
    if haskey(case, "added")
        note("added_test_on_original", first(tests(dir; only=case["added"])), "pass")
    end
    edit(dir, case)
    try
        got, seconds = tests(dir)
        row["suite_seconds"] = seconds
        note("suite_on_edit", got, case["tests"])
        class, seconds = static(dir, case)
        row["ripr_seconds"] = seconds
        note("ripr", class, case["static"])
        if haskey(case, "added")
            note("added_test_on_edit", first(tests(dir; only=case["added"])), "fail")
            suite = joinpath(dir, "test", "runtests.jl")
            original = read(suite, String)
            try
                write(suite, original, "\n", case["added"], "\n")
                class, _ = static(dir, case)
                after = case["static"] == "static_unknown" ? "static_unknown" : "exposed"
                note("ripr_after_added_test", class, after)
            finally
                write(suite, original)
            end
        end
    finally
        edit(dir, case; undo=true)
    end
    push!(results, row)
    println(join(("$k=$(row[k])" for k in sort!(collect(keys(row)))), "  "))
end

open(joinpath(WORK, "results.toml"), "w") do io
    TOML.print(io, Dict("julia" => string(VERSION), "result" => results); sorted=true)
end
foreach(println, bad)
exit(isempty(bad) ? 0 : 1)
