-- Characterize the actual synchronous Neovim API and optional public CLI transport.
-- The Python driver supplies isolated state and absolute executable paths.
local plugin, root, rg, peer = arg[1], arg[2], arg[3], arg[4]
vim.opt.runtimepath:prepend(plugin)
local scoper = require("scoper")
scoper.setup({ project = { root = root }, lsp = { mode = "disabled" } })
assert(scoper.new("cpp").persisted)
assert(scoper.add({ "src/**/*.{cpp,hpp}" }).persisted)
assert(scoper.exclude({ "generated" }).persisted)
assert(scoper.toggle().persisted)

local matches = scoper.matcher()
local excluded_directory = scoper.excluded_directory_matcher()
local snapshot = scoper.snapshot()
local paths, expected = {}, {}
for i = 1, 64 do
  local stem = ({ "src/hand written", "src/generated", "other", "src/deep" })[(i - 1) % 4 + 1]
  paths[i] = stem .. "/future " .. i .. ".cpp"
  expected[i] = i % 4 == 1 or i % 4 == 0
  assert(not vim.uv.fs_stat(root .. "/" .. paths[i]))
end
-- Pickers keep their capture even as the editor activates a different scope.
assert(scoper.use("default").persisted)
assert(scoper.matcher()(paths[2]))
assert(excluded_directory(root .. "/other"))
assert(not excluded_directory(root .. "/src"))
assert(not excluded_directory(root))

local function run_process(argv, input)
  local p = vim.system(argv, { stdin = input, text = true, cwd = root }):wait(5000)
  assert(p.code == 0 and p.signal == 0, p.stderr)
  return p.stdout
end
local function match_remote(names)
  local request = { protocol = 1, op = "scope.match", project_root = root, input = {
    snapshot = { scope = snapshot.scope, enabled = snapshot.enabled, definition = snapshot.definition },
    paths = names,
  } }
  local out = run_process({ peer, "api", "--protocol", "1" }, vim.json.encode(request))
  local response = vim.json.decode(out)
  assert(response.protocol == 1 and response.ok)
  return response.result.matches
end
local function measure(f)
  local start = vim.uv.hrtime()
  f()
  return (vim.uv.hrtime() - start) / 1e6
end
local samples = {}
for i = 1, 25 do
  local s = {}
  s.captured_64_ms = measure(function()
    for n, path in ipairs(paths) do assert(matches(path) == expected[n]) end
  end)
  s.rg_version_ms = measure(function()
    assert(run_process({ rg, "--version" }):find("ripgrep", 1, true))
  end)
  if peer then
    s.cli_batch_64_ms = measure(function()
      assert(vim.deep_equal(match_remote(paths), expected))
    end)
    s.cli_per_row_64_ms = measure(function()
      for n, path in ipairs(paths) do
        local reply = match_remote({ path })
        assert(#reply == 1 and reply[1] == expected[n])
      end
    end)
  end
  samples[i] = s
end
io.write(vim.json.encode(samples), "\n")
