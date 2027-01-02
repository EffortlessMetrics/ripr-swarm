use strict;
use warnings;
use Test::More;
use Captures;

my $read = Captures::reading(5);
is(abs($read->()), 5, 'magnitude of the reading');

done_testing;
