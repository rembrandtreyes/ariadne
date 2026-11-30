//! Ruby call resolution: constants, ancestors, `self`, mixins, `new`, and
//! Minitest's spec DSL. A call is linked only where the lookup Ruby itself
//! would do ends at one definition.

mod common;

use common::{assert_target, assert_unlinked, call, index};

#[test]
fn ruby_calls_without_parentheses_and_inside_blocks_are_recorded() {
    let calls = index(&[(
        "lib/box.rb",
        "class Box\n\
         \x20 def size\n\
         \x20   1\n\
         \x20 end\n\
         \x20 def total(items)\n\
         \x20   count = size\n\
         \x20   items.each { |i| wrap(size) }\n\
         \x20   count\n\
         \x20 end\n\
         \x20 def wrap(x)\n\
         \x20   x\n\
         \x20 end\n\
         end\n",
    )]);
    assert_target(&calls, "lib/box.rb", 6, "size", "lib/box.rb:Box#size");
    assert_target(&calls, "lib/box.rb", 7, "wrap", "lib/box.rb:Box#wrap");
    assert_target(&calls, "lib/box.rb", 7, "size", "lib/box.rb:Box#size");
    // `count` and `x` are local variables, not calls.
    assert!(
        !calls.iter().any(|c| c.name == "count" || c.name == "x"),
        "{calls:#?}"
    );
}

#[test]
fn ruby_method_is_found_through_included_modules_before_the_superclass() {
    let calls = index(&[
        (
            "lib/mix.rb",
            "module Mix\n\
             \x20 def which; end\n\
             end\n",
        ),
        (
            "lib/parent.rb",
            "class Parent\n\
             \x20 def which; end\n\
             \x20 def shared; end\n\
             end\n",
        ),
        (
            "lib/child.rb",
            "class Child < Parent\n\
             \x20 include Mix\n\
             \x20 def go\n\
             \x20   which\n\
             \x20   shared\n\
             \x20 end\n\
             end\n",
        ),
    ]);
    assert_target(&calls, "lib/child.rb", 4, "which", "lib/mix.rb:Mix#which");
    assert_target(
        &calls,
        "lib/child.rb",
        5,
        "shared",
        "lib/parent.rb:Parent#shared",
    );
}

#[test]
fn ruby_new_runs_the_initialize_the_class_would_find() {
    let calls = index(&[(
        "lib/shapes.rb",
        "class Base\n\
         \x20 def initialize(a); end\n\
         \x20 def self.make; new(1); end\n\
         end\n\
         class Kid < Base\n\
         end\n\
         class Plain\n\
         end\n\
         def driver\n\
         \x20 Kid.new(1)\n\
         \x20 Plain.new\n\
         \x20 Kid.make\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/shapes.rb",
        3,
        "new",
        "lib/shapes.rb:Base#initialize",
    );
    assert_target(
        &calls,
        "lib/shapes.rb",
        10,
        "Kid.new",
        "lib/shapes.rb:Base#initialize",
    );
    assert_unlinked(&calls, "lib/shapes.rb", 11, "Plain.new", "builtin");
    // Class methods are inherited.
    assert_target(
        &calls,
        "lib/shapes.rb",
        12,
        "Kid.make",
        "lib/shapes.rb:Base.make",
    );
}

#[test]
fn ruby_constants_are_looked_up_in_the_lexical_scope_first() {
    let calls = index(&[
        (
            "lib/a.rb",
            "module A\n\
             \x20 class X\n\
             \x20   def self.foo; end\n\
             \x20 end\n\
             \x20 module B\n\
             \x20   def self.run\n\
             \x20     X.foo\n\
             \x20     ::X.foo\n\
             \x20     A::X.foo\n\
             \x20   end\n\
             \x20 end\n\
             end\n",
        ),
        (
            "lib/x.rb",
            "class X\n\
             \x20 def self.foo; end\n\
             end\n",
        ),
    ]);
    assert_target(&calls, "lib/a.rb", 7, "X.foo", "lib/a.rb:A::X.foo");
    assert_target(&calls, "lib/a.rb", 8, "::X.foo", "lib/x.rb:X.foo");
    assert_target(&calls, "lib/a.rb", 9, "A::X.foo", "lib/a.rb:A::X.foo");
}

#[test]
fn ruby_compact_class_names_reopen_the_same_class() {
    let calls = index(&[
        (
            "lib/rack/utils.rb",
            "module Rack\n\
             \x20 module Utils\n\
             \x20   def self.escape(s); s; end\n\
             \x20 end\n\
             end\n",
        ),
        (
            "lib/rack/auth/basic.rb",
            "module Rack\n\
             \x20 module Auth\n\
             \x20 end\n\
             end\n\
             class Rack::Auth::Basic\n\
             \x20 def call(env)\n\
             \x20   Rack::Utils.escape(env)\n\
             \x20   Utils.escape(env)\n\
             \x20 end\n\
             end\n",
        ),
    ]);
    assert_target(
        &calls,
        "lib/rack/auth/basic.rb",
        7,
        "Rack::Utils.escape",
        "lib/rack/utils.rb:Rack::Utils.escape",
    );
    // `class Rack::Auth::Basic` opens no `Rack` scope: `Utils` is not
    // `Rack::Utils` there.
    let bare = call(&calls, "lib/rack/auth/basic.rb", 8, "Utils.escape");
    assert_eq!(bare.target, None, "{bare:?}");
}

#[test]
fn ruby_local_variable_takes_the_type_of_what_is_assigned() {
    let calls = index(&[(
        "lib/kid.rb",
        "class Base\n\
         \x20 def shared; end\n\
         end\n\
         class Kid < Base\n\
         end\n\
         class Other\n\
         \x20 def shared; end\n\
         end\n\
         def work(flag)\n\
         \x20 x = Kid.new\n\
         \x20 x.shared\n\
         \x20 y = flag ? Kid.new : Base.new\n\
         \x20 y.shared\n\
         \x20 z = flag ? Kid.new : Other.new\n\
         \x20 z.shared\n\
         \x20 flag.shared\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/kid.rb",
        11,
        "x.shared",
        "lib/kid.rb:Base#shared",
    );
    assert_target(
        &calls,
        "lib/kid.rb",
        13,
        "y.shared",
        "lib/kid.rb:Base#shared",
    );
    assert_unlinked(&calls, "lib/kid.rb", 15, "z.shared", "unknown");
    // A parameter's class is not known; a same-named method is no evidence.
    assert_unlinked(&calls, "lib/kid.rb", 16, "flag.shared", "unknown");
}

#[test]
fn ruby_writer_and_reader_are_different_methods() {
    let calls = index(&[(
        "lib/widget.rb",
        "class Widget\n\
         \x20 attr_accessor :size\n\
         \x20 def grow\n\
         \x20   self.size = size + 1\n\
         \x20 end\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/widget.rb",
        4,
        "self.size=",
        "lib/widget.rb:Widget#size=",
    );
    assert_target(
        &calls,
        "lib/widget.rb",
        4,
        "size",
        "lib/widget.rb:Widget#size",
    );
}

#[test]
fn ruby_class_methods_come_from_self_class_bodies_extend_and_module_function() {
    let calls = index(&[(
        "lib/tools.rb",
        "module ClassHelpers\n\
         \x20 def chelp; end\n\
         end\n\
         class Widget\n\
         \x20 extend ClassHelpers\n\
         \x20 class << self\n\
         \x20   def meta; chelp; end\n\
         \x20 end\n\
         end\n\
         module SelfExt\n\
         \x20 extend self\n\
         \x20 def helper; end\n\
         end\n\
         module MF\n\
         \x20 module_function\n\
         \x20 def one; end\n\
         end\n\
         module MF2\n\
         \x20 def two; end\n\
         \x20 module_function :two\n\
         end\n\
         def driver\n\
         \x20 Widget.meta\n\
         \x20 Widget.chelp\n\
         \x20 SelfExt.helper\n\
         \x20 MF.one\n\
         \x20 MF2.two\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/tools.rb",
        7,
        "chelp",
        "lib/tools.rb:ClassHelpers#chelp",
    );
    assert_target(
        &calls,
        "lib/tools.rb",
        23,
        "Widget.meta",
        "lib/tools.rb:Widget.meta",
    );
    assert_target(
        &calls,
        "lib/tools.rb",
        24,
        "Widget.chelp",
        "lib/tools.rb:ClassHelpers#chelp",
    );
    assert_target(
        &calls,
        "lib/tools.rb",
        25,
        "SelfExt.helper",
        "lib/tools.rb:SelfExt#helper",
    );
    assert_target(&calls, "lib/tools.rb", 26, "MF.one", "lib/tools.rb:MF#one");
    // `module_function :two` makes a singleton copy where it is written.
    let copy = call(&calls, "lib/tools.rb", 27, "MF2.two");
    let target = copy.target.as_deref().unwrap_or_default();
    assert_eq!(target, "lib/tools.rb:MF2.two", "{copy:?}");
}

#[test]
fn ruby_alias_runs_the_original_method() {
    let calls = index(&[(
        "lib/aliased.rb",
        "class Aliased\n\
         \x20 def orig; end\n\
         \x20 alias_method :copy, :orig\n\
         \x20 alias copy2 orig\n\
         \x20 def use\n\
         \x20   copy\n\
         \x20   copy2\n\
         \x20 end\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/aliased.rb",
        6,
        "copy",
        "lib/aliased.rb:Aliased#orig",
    );
    assert_target(
        &calls,
        "lib/aliased.rb",
        7,
        "copy2",
        "lib/aliased.rb:Aliased#orig",
    );
}

#[test]
fn ruby_spec_blocks_are_classes_and_methods() {
    let calls = index(&[(
        "test/thing_spec.rb",
        "module SpecHelp\n\
         \x20 def helpme; end\n\
         end\n\
         describe \"Things\" do\n\
         \x20 include SpecHelp\n\
         \x20 let(:thing) { helpme }\n\
         \x20 it \"works\" do\n\
         \x20   helpme\n\
         \x20   thing\n\
         \x20 end\n\
         \x20 describe \"nested\" do\n\
         \x20   it \"deep\" do\n\
         \x20     thing\n\
         \x20   end\n\
         \x20 end\n\
         end\n",
    )]);
    let in_it = call(&calls, "test/thing_spec.rb", 8, "helpme");
    assert_eq!(in_it.caller, "describe Things#works", "{in_it:?}");
    assert_target(
        &calls,
        "test/thing_spec.rb",
        8,
        "helpme",
        "test/thing_spec.rb:SpecHelp#helpme",
    );
    assert_target(
        &calls,
        "test/thing_spec.rb",
        9,
        "thing",
        "test/thing_spec.rb:describe Things#thing",
    );
    // A nested `describe` inherits what the enclosing one defines.
    assert_target(
        &calls,
        "test/thing_spec.rb",
        13,
        "thing",
        "test/thing_spec.rb:describe Things#thing",
    );
}

#[test]
fn ruby_block_run_with_another_self_is_not_linked() {
    let calls = index(&[(
        "lib/k.rb",
        "class K\n\
         \x20 def shared; end\n\
         \x20 def work\n\
         \x20   instance_eval { shared }\n\
         \x20 end\n\
         end\n",
    )]);
    assert_unlinked(&calls, "lib/k.rb", 4, "shared", "unknown");
}

#[test]
fn ruby_top_level_def_is_a_method_of_object() {
    let calls = index(&[(
        "lib/top.rb",
        "def top_fn; end\n\
         class Kid\n\
         \x20 def work\n\
         \x20   top_fn\n\
         \x20 end\n\
         end\n\
         class Failure < StandardError\n\
         \x20 def work\n\
         \x20   top_fn\n\
         \x20 end\n\
         end\n\
         top_fn\n",
    )]);
    assert_target(&calls, "lib/top.rb", 4, "top_fn", "lib/top.rb:top_fn");
    assert_target(&calls, "lib/top.rb", 12, "top_fn", "lib/top.rb:top_fn");
    // `StandardError` and its ancestors may define the name.
    assert_unlinked(&calls, "lib/top.rb", 9, "top_fn", "unknown");
}

#[test]
fn ruby_method_defined_in_two_files_of_one_class_is_ambiguous() {
    let calls = index(&[
        (
            "lib/one.rb",
            "class Twice\n\
             \x20 def dup_m; end\n\
             end\n",
        ),
        (
            "lib/two.rb",
            "class Twice\n\
             \x20 def dup_m; end\n\
             \x20 def call_it\n\
             \x20   dup_m\n\
             \x20 end\n\
             end\n",
        ),
    ]);
    assert_unlinked(&calls, "lib/two.rb", 4, "dup_m", "ambiguous");
}

#[test]
fn ruby_kernel_methods_the_repository_does_not_define_are_builtins() {
    let calls = index(&[(
        "lib/k.rb",
        "class K\n\
         \x20 def work\n\
         \x20   puts \"x\"\n\
         \x20   raise ArgumentError, \"y\"\n\
         \x20 end\n\
         end\n",
    )]);
    assert_unlinked(&calls, "lib/k.rb", 3, "puts", "builtin");
    assert_unlinked(&calls, "lib/k.rb", 4, "raise", "builtin");
}

#[test]
fn ruby_spec_blocks_see_the_local_variables_around_them() {
    let calls = index(&[(
        "test/logger_spec.rb",
        "describe \"Logger\" do\n\
         \x20 length = 123\n\
         \x20 it \"logs\" do\n\
         \x20   length.to_s\n\
         \x20 end\n\
         \x20 def length\n\
         \x20   1\n\
         \x20 end\n\
         end\n",
    )]);
    // `length` is the block's local variable, not the method.
    assert!(!calls.iter().any(|c| c.name == "length"), "{calls:#?}");
}

#[test]
fn ruby_variables_of_sibling_blocks_are_separate() {
    let calls = index(&[(
        "test/lock_spec.rb",
        "class Lock\n\
         \x20 def synchronized; end\n\
         end\n\
         describe \"Lock\" do\n\
         \x20 it \"one\" do\n\
         \x20   lock = Lock.new\n\
         \x20   lock.synchronized\n\
         \x20 end\n\
         \x20 it \"two\" do\n\
         \x20   lock = Object.new\n\
         \x20 end\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "test/lock_spec.rb",
        7,
        "lock.synchronized",
        "test/lock_spec.rb:Lock#synchronized",
    );
}

#[test]
fn ruby_spec_dsl_in_a_class_body_defines_methods() {
    let calls = index(&[(
        "test/request_test.rb",
        "class Helper\n\
         \x20 def self.make; end\n\
         end\n\
         class RequestTest < Minitest::Spec\n\
         \x20 it \"makes\" do\n\
         \x20   Helper.make\n\
         \x20 end\n\
         end\n",
    )]);
    let made = call(&calls, "test/request_test.rb", 6, "Helper.make");
    assert_eq!(made.caller, "RequestTest#makes", "{made:?}");
}

#[test]
fn ruby_class_written_in_a_block_is_named_where_the_block_is() {
    let calls = index(&[(
        "test/builder_spec.rb",
        "describe \"Builder\" do\n\
         \x20 class AppClass\n\
         \x20   def initialize; end\n\
         \x20 end\n\
         \x20 it \"runs\" do\n\
         \x20   AppClass.new\n\
         \x20 end\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "test/builder_spec.rb",
        6,
        "AppClass.new",
        "test/builder_spec.rb:describe Builder::AppClass#initialize",
    );
}

#[test]
fn ruby_rescued_exception_and_dup_keep_their_class() {
    let calls = index(&[(
        "lib/recursive.rb",
        "class ForwardRequest < StandardError\n\
         \x20 def env; end\n\
         end\n\
         class Recursive\n\
         \x20 def call(env)\n\
         \x20   dup._call(env)\n\
         \x20 end\n\
         \x20 def _call(env)\n\
         \x20   run(env)\n\
         \x20 rescue ForwardRequest => req\n\
         \x20   req.env\n\
         \x20 end\n\
         \x20 def run(env); end\n\
         end\n",
    )]);
    assert_target(
        &calls,
        "lib/recursive.rb",
        6,
        "dup._call",
        "lib/recursive.rb:Recursive#_call",
    );
    assert_target(
        &calls,
        "lib/recursive.rb",
        11,
        "req.env",
        "lib/recursive.rb:ForwardRequest#env",
    );
}

#[test]
fn ruby_new_on_a_receiver_of_unknown_class_is_unknown_not_builtin() {
    let calls = index(&[(
        "lib/req.rb",
        "class Req\n\
         \x20 def initialize(env); end\n\
         end\n\
         def build(env)\n\
         \x20 c = Class.new(Req)\n\
         \x20 c.new(env)\n\
         end\n",
    )]);
    assert_unlinked(&calls, "lib/req.rb", 6, "c.new", "unknown");
}

#[test]
fn ruby_constants_are_found_through_included_modules() {
    let calls = index(&[
        (
            "lib/liquid/template.rb",
            "module Liquid\n\
             \x20 class Template\n\
             \x20   def self.parse(source); end\n\
             \x20 end\n\
             end\n",
        ),
        (
            "test/template_test.rb",
            "class TemplateTest < Minitest::Test\n\
             \x20 include Liquid\n\
             \x20 def test_parse\n\
             \x20   Template.parse(\"x\")\n\
             \x20 end\n\
             end\n",
        ),
    ]);
    // `Template` is a constant of `Liquid`, which the class includes.
    assert_target(
        &calls,
        "test/template_test.rb",
        4,
        "Template.parse",
        "lib/liquid/template.rb:Liquid::Template.parse",
    );
}

#[test]
fn ruby_singleton_class_of_an_unknown_self_defines_no_methods_of_the_enclosing_class() {
    let calls = index(&[(
        "test/strainer_test.rb",
        "class StrainerTest < Minitest::Test\n\
         \x20 def test_include\n\
         \x20   mod = Module.new do\n\
         \x20     class << self\n\
         \x20       attr_accessor :include_count\n\
         \x20       def included(_mod)\n\
         \x20         self.include_count += 1\n\
         \x20       end\n\
         \x20     end\n\
         \x20   end\n\
         \x20 end\n\
         end\n",
    )]);
    // The module the block makes is not the test class; its accessor is
    // a method of the repository all the same.
    let reader = call(&calls, "test/strainer_test.rb", 7, "self.include_count");
    assert_eq!(reader.target, None, "{reader:?}");
    assert_eq!(reader.resolution, "unknown", "{reader:?}");
}
