<!-- section: Fixed -->
- Python: a function nested inside a method no longer reads `no_static_path`
  when tests call the enclosing method and the method calls the nested def;
  the finding follows the method's own bound-receiver relation. The same
  chain now reaches a def nested two levels deep, and a test of a same-named
  module function no longer relates to a def nested in a method (#19075,
  #19074).
