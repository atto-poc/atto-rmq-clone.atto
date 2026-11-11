%% Erlang/OTP BEAM process-per-connection AMQP preface comparator.
%% One TCP accept, one spawned BEAM process, one canonical 36-byte reply.
%% No RabbitMQ queue, no confirms, no persistence, no full AMQP negotiation.
-module(atto_preface_bench).
-export([main/0]).
-define(HEADER, <<"AMQP", 0, 0, 9, 1>>).
-define(START, <<1, 0, 0, 0, 0, 0, 28, 0, 10, 0, 10, 0, 9, 0, 0, 0, 0, 0, 0, 0, 5, 80, 76, 65, 73, 78, 0, 0, 0, 5, 101, 110, 95, 85, 83, 206>>).

main() ->
    {ok, Listener} = gen_tcp:listen(15678,
        [binary, {ip, {127,0,0,1}}, {active, false},
         {reuseaddr, true}, {packet, raw}, {backlog, 128}]),
    ok = serve(Listener, 450),
    ok = gen_tcp:close(Listener),
    halt(0).

serve(_Listener, 0) -> ok;
serve(Listener, Remaining) ->
    {ok, Sock} = gen_tcp:accept(Listener, 5000),
    Parent = self(),
    Worker = spawn(fun() ->
        receive
            go ->
                Result = process(Sock),
                gen_tcp:close(Sock),
                Parent ! {finished, self(), Result}
        end
    end),
    ok = gen_tcp:controlling_process(Sock, Worker),
    Worker ! go,
    receive
        {finished, Worker, ok} -> serve(Listener, Remaining - 1);
        {finished, Worker, Error} -> error({amqp_preface_failed, Error})
    after 5000 -> error(worker_timeout)
    end.

process(Sock) ->
    case gen_tcp:recv(Sock, 8, 5000) of
        {ok, ?HEADER} -> gen_tcp:send(Sock, ?START);
        {ok, _Other} -> {error, bad_preface};
        Error -> Error
    end.
