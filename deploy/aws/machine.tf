data "aws_ssm_parameter" "ami" {
  name = "/aws/service/ecs/optimized-ami/amazon-linux-2023/arm64/recommended/image_id"
}

# The wallet, the node keys and the ledger. A disk attaches to one machine at a time, so two copies of
# this node can never sign at once, which would burn half its stake.
resource "aws_ebs_volume" "data" {
  availability_zone = aws_subnet.node.availability_zone
  size              = var.disk_gb
  type              = "gp3"
  encrypted         = true
  tags              = { Name = "${var.name}-data" }

  lifecycle {
    prevent_destroy = true
  }
}

resource "aws_volume_attachment" "data" {
  device_name                    = "/dev/sdf"
  volume_id                      = aws_ebs_volume.data.id
  instance_id                    = aws_instance.node.id
  stop_instance_before_detaching = true
}

resource "aws_instance" "node" {
  ami                         = data.aws_ssm_parameter.ami.insecure_value
  instance_type               = var.instance_type
  subnet_id                   = aws_subnet.node.id
  vpc_security_group_ids      = [aws_security_group.node.id]
  iam_instance_profile        = aws_iam_instance_profile.machine.name
  user_data_replace_on_change = true
  user_data = templatefile("${path.module}/start.sh.tftpl", {
    cluster = aws_ecs_cluster.node.name
    folder  = var.folder
    disk    = "/dev/disk/by-id/nvme-Amazon_Elastic_Block_Store_${replace(aws_ebs_volume.data.id, "-", "")}"
  })

  credit_specification {
    cpu_credits = "standard" # slow down rather than cost more
  }
  metadata_options {
    http_tokens                 = "required"
    http_put_response_hop_limit = 1
  }
  root_block_device {
    encrypted   = true
    volume_type = "gp3"
  }

  tags = { Name = var.name }

  lifecycle {
    ignore_changes = [ami] # a new image replaces the machine only when you ask, see ../README.md
  }
}

resource "aws_dlm_lifecycle_policy" "backup" {
  description        = "Daily copies of the ${var.name} disk"
  execution_role_arn = aws_iam_role.backup.arn
  state              = "ENABLED"
  policy_details {
    resource_types = ["VOLUME"]
    target_tags    = { Name = "${var.name}-data" }
    schedule {
      name = "daily"
      create_rule {
        interval = 24
        times    = ["18:00"]
      }
      retain_rule {
        count = 7
      }
      copy_tags = true
    }
  }
}
