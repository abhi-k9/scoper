-- Compare ref and native in the same Neovim, alternating order across 25 paired samples.
-- Arguments are absolute paths to the reference plugin, Rust adapter, and built library.
vim.opt.runtimepath:prepend(arg[1])
vim.opt.runtimepath:prepend(arg[2])
local scope = require("scoper.scope")
local native = require("scoper.native").load(arg[3])
local root = vim.fs.normalize(vim.fn.tempname())
local definition = { include = { "src/hot/**/*.cpp" }, exclude = { "generated" } }
local snapshot = { definition = definition, enabled = true }
local names = {}
for i = 0, 4095 do
  local module = i % 2 == 0 and "cold" or "hot"
  local group = i % 8 == 7 and "generated" or "group " .. i % 32
  names[#names + 1] = ("src/%s/%s/unit %d.cpp"):format(module, group, i)
end
local runs = { reference = {}, rust = {} }
local function sample(name)
  local start = vim.uv.hrtime()
  local pred
  if name == "reference" then pred = scope.compile(definition, root)
  else pred = native(root, snapshot).matches end
  local captured = vim.uv.hrtime()
  local count = 0
  for _, file in ipairs(names) do if pred(file) then count = count + 1 end end
  local finished = vim.uv.hrtime()
  assert(count == 1536)
  table.insert(runs[name], { capture_ms = (captured - start) / 1e6, batch_ms = (finished - captured) / 1e6 })
end
for i = 1, 25 do
  if i % 2 == 0 then sample("reference"); sample("rust") else sample("rust"); sample("reference") end
end
io.write(vim.json.encode(runs), "\n")
