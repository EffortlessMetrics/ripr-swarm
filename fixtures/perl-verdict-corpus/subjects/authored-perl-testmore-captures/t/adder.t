use strict;
use warnings;
use Test::More;
use Captures;

my $add = Captures::adder(5);
is($add->(3), 8, 'offset is added to the input');

done_testing;
