-- Run one unmodified pinned plugin spec with the two synchronous callbacks in Rust.
local plugin, plenary, adapter, lib, spec = arg[1], arg[2], arg[3], arg[4], arg[5]
local temp = vim.fn.tempname()
for _, kind in ipairs({ "STATE", "DATA", "CONFIG", "CACHE" }) do
  vim.env["XDG_" .. kind .. "_HOME"] = temp .. "/" .. kind
end
vim.opt.runtimepath:prepend(plugin)
vim.opt.runtimepath:append(plenary)
vim.opt.runtimepath:prepend(adapter)
local compile = require("scoper.native").load(lib)
local scope = require("scoper.scope")
scope.compile = function(definition, root)
  return compile(root, { enabled = true, definition = definition }).matches
end
scope.excluded_directory_matcher = function(definition, root, enabled)
  return compile(root, { enabled = enabled ~= false, definition = definition }).excluded_directory
end
require("plenary.busted").run(plugin .. "/tests/" .. spec .. "_spec.lua")
