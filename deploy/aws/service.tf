resource "aws_ecr_repository" "node" {
  name                 = var.name
  image_tag_mutability = "IMMUTABLE"
  image_scanning_configuration {
    scan_on_push = true
  }
}

resource "aws_cloudwatch_log_group" "node" {
  name              = "/ecs/${var.name}"
  retention_in_days = 30
}

resource "aws_ecs_cluster" "node" {
  name = var.name
}

resource "aws_ecs_task_definition" "node" {
  family                   = var.name
  requires_compatibilities = ["EC2"]
  # Without a bridge in between, the node sees who is really calling and can limit each address.
  network_mode       = "host"
  execution_role_arn = aws_iam_role.start.arn

  volume {
    name      = "data"
    host_path = "/mnt/skyechain/${var.folder}"
  }

  container_definitions = jsonencode([{
    name                   = "node"
    image                  = "${aws_ecr_repository.node.repository_url}:${var.image_tag}"
    command                = concat(var.options, var.explorer ? ["--api", "0.0.0.0:${local.explorer_port}"] : [])
    essential              = true
    memory                 = 1536
    memoryReservation      = 512
    readonlyRootFilesystem = true
    linuxParameters        = { capabilities = { add = [], drop = ["ALL"] } }
    dockerSecurityOptions  = ["no-new-privileges"]
    mountPoints            = [{ sourceVolume = "data", containerPath = "/data" }]
    portMappings           = [for p in [26656, 26657] : { containerPort = p, hostPort = p, protocol = "tcp" }]
    secrets                = [{ name = "SKYECHAIN_PASSPHRASE", valueFrom = local.passphrase_arn }]
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.node.name
        awslogs-region        = var.region
        awslogs-stream-prefix = "node"
      }
    }
  }])
}

resource "aws_ecs_service" "node" {
  name            = var.name
  cluster         = aws_ecs_cluster.node.id
  task_definition = aws_ecs_task_definition.node.arn
  launch_type     = "EC2"

  # Stop the old copy before starting the new one. Never raise either number: two copies sign twice.
  desired_count                      = 1
  deployment_minimum_healthy_percent = 0
  deployment_maximum_percent         = 100
  availability_zone_rebalancing      = "DISABLED"

  depends_on = [aws_iam_role_policy.start, aws_volume_attachment.data]
}
