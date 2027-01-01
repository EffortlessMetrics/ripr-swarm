use strict;
use warnings;
use Test::More;
use Captures;

my $add = Captures::running_total(5);
$add->(2);
is($add->(3), 10, 'total includes both deposits');

done_testing;
