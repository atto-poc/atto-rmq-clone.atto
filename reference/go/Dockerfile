FROM golang:1.23-alpine AS build
WORKDIR /src
COPY go.mod *.go ./
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /atto-rmq-reference .

FROM scratch
COPY --from=build /atto-rmq-reference /atto-rmq-reference
USER 65532:65532
EXPOSE 5672
ENTRYPOINT ["/atto-rmq-reference"]
